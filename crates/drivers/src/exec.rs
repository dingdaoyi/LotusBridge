//! JSON-lines subprocess driver — this is the plugin mechanism.
//!
//! A plugin is an executable that speaks one JSON object per line on stdin/stdout.
//! One device session = one child process. A sink plugin is the same protocol with `send`.
//!
//! ```text
//! → {"op":"describe"}
//! ← {"kind":"poll","label":"CPU 温度","version":"1.0.0","deviceSchema":{…},"decodeSchema":{…},
//!    "pointColumns":[{"key":"address","label":"传感器"}],
//!    "doc":{"title":"说明","url":"https://…","bodyMd":"…"}}
//! → {"op":"open","device":{"id":1,"name":"pi","config":{…}}}          ← {"ok":true}
//! → {"op":"read","points":[{"id":7,"address":"core0","decode":{…}}]}
//! ← {"point":7,"value":45.2}
//! ← {"point":8,"error":"no such core"}
//! → {"op":"write","point":{…},"value":true}                           ← {"point":7,"value":true} | {"error":"…"}
//! → {"op":"subscribe","points":[…]}      (kind push/both; then push one line per value whenever)
//! → {"op":"send","event":{…}}           (sink plugins)                ← {"ok":true} | {"error":"…"}
//! ```
//! See `plugins/lotus_plugin.py` for a 60-line helper so authors only write `read()`/`write()`.
use async_trait::async_trait;
use lotus_core::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, mpsc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub label: String,
    pub kind: Kind,
    pub version: String,
    pub device_schema: Json,
    pub decode_schema: Json,
    pub point_columns: Vec<PointCol>,
    pub doc: Doc,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            label: String::new(),
            kind: Kind::Poll,
            version: "0.0.0".into(),
            device_schema: json!({}),
            decode_schema: json!({}),
            point_columns: vec![],
            doc: Doc::default(),
        }
    }
}

/// `program arg1 arg2` → (program, args). No quoting rules; args must be space-free.
/// or extend to a real lexer if a plugin ever needs it.
pub fn split_command(cmd: &str) -> (String, Vec<String>) {
    let mut it = cmd.split_whitespace();
    (
        it.next().unwrap_or_default().to_string(),
        it.map(String::from).collect(),
    )
}

/// Receives every stderr line a plugin writes, tagged with the plugin name (or the command for
/// raw exec sinks). The engine installs one to keep a per-plugin log ring for the UI.
type StderrHook = Box<dyn Fn(&str, &str) + Send + Sync>;
static STDERR_HOOK: std::sync::OnceLock<StderrHook> = std::sync::OnceLock::new();

pub fn set_stderr_hook(hook: StderrHook) {
    let _ = STDERR_HOOK.set(hook);
}

struct Proc {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    lines: broadcast::Sender<String>,
    /// serialises request/response pairs on the same process
    req: Mutex<()>,
}

impl Proc {
    fn spawn(program: &str, args: &[String], cwd: Option<PathBuf>, tag: &str) -> Result<Arc<Self>> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(d) = cwd {
            cmd.current_dir(d);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::msg(format!("启动 {program:?} 失败: {e}")))?;
        let stdin = child.stdin.take().ok_or_else(|| Error::msg("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::msg("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| Error::msg("no stderr"))?;
        let (tx, _) = broadcast::channel(256);
        tokio::spawn({
            let tx = tx.clone();
            async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    if !l.trim().is_empty() {
                        let _ = tx.send(l);
                    }
                }
            }
        });
        let tag = tag.to_string();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                tracing::warn!(target: "plugin", plugin = %tag, "{l}");
                if let Some(h) = STDERR_HOOK.get() {
                    h(&tag, &l);
                }
            }
        });
        Ok(Arc::new(Self {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            lines: tx,
            req: Mutex::new(()),
        }))
    }

    async fn alive(&self) -> Result<()> {
        let mut c = self.child.lock().await;
        match c.try_wait()? {
            None => Ok(()),
            Some(st) => Err(Error::msg(format!("插件进程已退出: {st}"))),
        }
    }

    /// Write one request line and collect `n` JSON-object replies; non-object lines are ignored.
    async fn call(&self, req: &Json, n: usize, timeout: Duration) -> Result<Vec<Json>> {
        let _g = self.req.lock().await;
        let mut rx = self.lines.subscribe();
        let line = serde_json::to_string(req)? + "\n";
        {
            let mut w = self.stdin.lock().await;
            w.write_all(line.as_bytes()).await?;
            w.flush().await?;
        }
        let mut out = Vec::with_capacity(n);
        let deadline = tokio::time::Instant::now() + timeout;
        while out.len() < n {
            let l = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .map_err(|_| Error::Timeout(timeout.as_millis() as u64))?
                .map_err(|_| Error::msg("插件进程已退出"))?;
            if let Ok(j) = serde_json::from_str::<Json>(&l) {
                if j.is_object() {
                    out.push(j);
                }
            }
        }
        Ok(out)
    }

    /// Fire-and-forget request (used to enter subscribe mode).
    async fn send_only(&self, req: &Json) -> Result<()> {
        let line = serde_json::to_string(req)? + "\n";
        let mut w = self.stdin.lock().await;
        w.write_all(line.as_bytes()).await?;
        w.flush().await?;
        Ok(())
    }

    async fn kill(&self) {
        let mut c = self.child.lock().await;
        let _ = c.kill().await;
    }
}

pub struct ExecProtocol {
    meta: ProtocolMeta,
    program: String,
    args: Vec<String>,
    name: String,
}

impl ExecProtocol {
    /// Run `describe` on a command and return its manifest (process is killed afterwards).
    pub async fn describe(command: &str) -> Result<Manifest> {
        let (prog, args) = split_command(command);
        if prog.is_empty() {
            return Err(Error::Config("命令为空".into()));
        }
        let p = Proc::spawn(&prog, &args, None, "describe")?;
        let r = p
            .call(&json!({"op":"describe"}), 1, Duration::from_secs(10))
            .await;
        p.kill().await;
        let j = r?
            .into_iter()
            .next()
            .ok_or_else(|| Error::msg("describe 无返回"))?;
        serde_json::from_value(j).map_err(|e| Error::Config(format!("describe 返回不合法: {e}")))
    }

    pub async fn from_command(name: &str, command: &str) -> Result<Self> {
        Ok(Self::from_manifest(
            name,
            command,
            Self::describe(command).await?,
        ))
    }

    pub fn from_manifest(name: &str, command: &str, m: Manifest) -> Self {
        let (program, args) = split_command(command);
        let point_columns = if m.point_columns.is_empty() {
            vec![PointCol {
                key: "address".into(),
                label: "标识".into(),
                widget: "input".into(),
                ..Default::default()
            }]
        } else {
            m.point_columns
        };
        Self {
            name: name.to_string(),
            meta: ProtocolMeta {
                name: name.into(),
                label: if m.label.is_empty() {
                    name.into()
                } else {
                    m.label
                },
                kind: m.kind,
                builtin: false,
                device_schema: m.device_schema,
                decode_schema: m.decode_schema,
                point_columns,
                doc: m.doc,
                address: None,
            },
            program,
            args,
        }
    }
}

fn line_to_sample(j: &Json) -> Option<(i64, Result<Value, String>)> {
    let id = j.get("point").and_then(Json::as_i64)?;
    if let Some(e) = j.get("error").and_then(Json::as_str) {
        return Some((id, Err(e.to_string())));
    }
    let v = j.get("value").cloned().unwrap_or(Json::Null);
    Some((
        id,
        Value::from_json(v).ok_or_else(|| "value 不是标量".to_string()),
    ))
}

pub struct ExecSession {
    proc: Arc<Proc>,
    timeout: Duration,
}

#[async_trait]
impl Session for ExecSession {
    fn supports_subscribe(&self) -> bool {
        true
    }

    async fn read(&self, points: &[Point]) -> Vec<Sample> {
        let req = json!({"op":"read","points": points.iter().map(|p| json!({"id":p.id,"address":p.address,"decode":p.decode})).collect::<Vec<_>>()});
        match self.proc.call(&req, points.len(), self.timeout).await {
            Ok(lines) => {
                let mut got: std::collections::HashMap<i64, Sample> =
                    std::collections::HashMap::new();
                for l in &lines {
                    if let Some((id, r)) = line_to_sample(l) {
                        got.insert(
                            id,
                            r.map(|v| Sample::ok(id, v))
                                .unwrap_or_else(|e| Sample::err(id, e)),
                        );
                    }
                }
                points
                    .iter()
                    .map(|p| {
                        got.remove(&p.id)
                            .unwrap_or_else(|| Sample::err(p.id, "插件未返回该点位"))
                    })
                    .collect()
            }
            Err(e) => points
                .iter()
                .map(|p| Sample::err(p.id, e.to_string()))
                .collect(),
        }
    }

    async fn write(&self, point: &Point, value: Value) -> Result<Value> {
        if !point.rw.write() {
            return Err(Error::msg("点位为只读"));
        }
        let req = json!({"op":"write","point":{"id":point.id,"address":point.address,"decode":point.decode},"value":value});
        let l = self
            .proc
            .call(&req, 1, self.timeout)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::msg("插件无返回"))?;
        if let Some(e) = l.get("error").and_then(Json::as_str) {
            return Err(Error::msg(e));
        }
        Ok(value)
    }

    async fn subscribe(&self, points: &[Point], tx: mpsc::Sender<Sample>) -> Result<()> {
        let req = json!({"op":"subscribe","points": points.iter().map(|p| json!({"id":p.id,"address":p.address,"decode":p.decode})).collect::<Vec<_>>()});
        self.proc.send_only(&req).await?;
        let mut rx = self.proc.lines.subscribe();
        tokio::spawn(async move {
            while let Ok(l) = rx.recv().await {
                let Ok(j) = serde_json::from_str::<Json>(&l) else {
                    continue;
                };
                if let Some((id, r)) = line_to_sample(&j) {
                    let _ = tx
                        .send(
                            r.map(|v| Sample::ok(id, v))
                                .unwrap_or_else(|e| Sample::err(id, e)),
                        )
                        .await;
                }
            }
        });
        Ok(())
    }

    async fn ping(&self) -> Result<()> {
        self.proc.alive().await
    }
}

#[async_trait]
impl Protocol for ExecProtocol {
    fn meta(&self) -> &ProtocolMeta {
        &self.meta
    }

    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>> {
        let timeout = Duration::from_millis(
            dev.config
                .get("timeoutMs")
                .and_then(Json::as_u64)
                .unwrap_or(5000),
        );
        let cwd = dev
            .config
            .get("cwd")
            .and_then(Json::as_str)
            .map(PathBuf::from);
        let proc = Proc::spawn(&self.program, &self.args, cwd, &self.name)?;
        let s = Arc::new(ExecSession { proc, timeout });
        let req = json!({"op":"open","device":{"id":dev.id,"name":dev.name,"config":dev.config}});
        if let Err(e) = s.proc.call(&req, 1, Duration::from_secs(10)).await {
            s.proc.kill().await;
            return Err(Error::msg(format!("open 失败: {e}")));
        }
        tracing::info!(device = %dev.name, plugin = %self.meta.name, "exec plugin opened");
        Ok(s)
    }
}

/// A sink implemented as a plugin process.
pub struct ExecSink {
    proc: Arc<Proc>,
    timeout: Duration,
}

impl ExecSink {
    /// `params` is the north app's own configuration (credentials, urls, …): it is handed to the
    /// plugin as the `open` payload, so a plugin that rejects it fails here instead of silently.
    pub async fn new(command: &str, timeout_ms: u64, params: &Json, tag: &str) -> Result<Self> {
        let (prog, args) = split_command(command);
        let proc = Proc::spawn(&prog, &args, None, tag)?;
        let timeout = Duration::from_millis(timeout_ms);
        let sink = Self { proc, timeout };
        let reply = sink.proc.call(&json!({ "op": "open", "device": params }), 1, timeout).await?;
        if let Some(e) = reply.first().and_then(|l| l.get("error")).and_then(Json::as_str) {
            sink.close().await;
            return Err(Error::msg(format!("插件拒绝配置: {e}")));
        }
        Ok(sink)
    }
}

#[async_trait]
impl Sink for ExecSink {
    async fn send(&self, ev: &SinkEvent) -> Result<()> {
        let l = self
            .proc
            .call(
                &json!({"op":"send","event": serde_json::to_value(ev)?}),
                1,
                self.timeout,
            )
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::msg("插件无返回"))?;
        if let Some(e) = l.get("error").and_then(Json::as_str) {
            return Err(Error::msg(e));
        }
        Ok(())
    }

    async fn close(&self) {
        self.proc.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn describe_read_write_against_a_shell_plugin() {
        // a plugin that answers describe/read/write with static JSON, using only `cat`-like tools
        let script = std::env::temp_dir().join("lotus-exec-test.sh");
        std::fs::write(&script, "#!/bin/sh\nwhile read -r line; do\n  case \"$line\" in\n    *describe*) echo '{\"label\":\"t\",\"kind\":\"poll\",\"version\":\"1\"}' ;;\n    *read*)  echo '{\"point\":7,\"value\":42}'; echo '{\"point\":8,\"error\":\"nope\"}' ;;\n    *write*) echo '{\"point\":7,\"value\":true}' ;;\n    *open*)  echo '{\"ok\":true}' ;;\n    *) echo '{\"ok\":true}' ;;\n  esac\ndone\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = script.to_string_lossy().to_string();

        let m = ExecProtocol::describe(&cmd).await.unwrap();
        assert_eq!(m.label, "t");

        let p = ExecProtocol::from_manifest("t", &cmd, m);
        let dev = Device {
            id: 1,
            name: "d".into(),
            protocol: "t".into(),
            config: json!({}),
            enabled: true,
        };
        let s = p.open(&dev).await.unwrap();
        let pts = vec![
            Point {
                id: 7,
                group_id: 1,
                name: "a".into(),
                address: "x".into(),
                rw: Rw::Rw,
                decode: json!({}),
                unit: None,
                description: None,
            },
            Point {
                id: 8,
                group_id: 1,
                name: "b".into(),
                address: "y".into(),
                rw: Rw::Rw,
                decode: json!({}),
                unit: None,
                description: None,
            },
        ];
        let r = s.read(&pts).await;
        assert_eq!(r[0].value, Some(Value::Int(42)));
        assert_eq!(r[1].error.as_deref(), Some("nope"));
        assert_eq!(
            s.write(&pts[0], Value::Bool(true)).await.unwrap(),
            Value::Bool(true)
        );
        let _ = std::fs::remove_file(&script);
    }
}
