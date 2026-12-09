//! Modbus TCP / RTU southbound driver.
//!
//! ```text
//! device.config (tcp) {host, port?=502, unitId?=1, timeoutMs?=3000}
//! device.config (rtu) {path, baud?=9600, parity?="none", dataBits?=8, stopBits?=1, unitId?=1, timeoutMs?=3000}
//! point.address       "{fc}!{register}"  3!100 holding · 4!100 input · 0!5 coil · 1!5 discrete
//! point.decode        {type: u16|i16|u32|i32|f32|f64|bit|bool|string, scale?, offset?, wordOrder?, bit?, len?}
//! ```
//! Contiguous registers are coalesced into single requests; one failed chunk marks only its own
//! points. RTU slaves on the same serial port share one `Context` and switch slave per request.
use async_trait::async_trait;
use lotus_core::*;
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tokio_modbus::client::{Context, Reader, Writer};
use tokio_modbus::slave::SlaveContext;
use tokio_modbus::Slave;

const MAX_REGS: u16 = 120;
const MAX_GAP: u16 = 4;
const MAX_COILS: u16 = 1900;
const MAX_COIL_GAP: u16 = 16;

fn d_host() -> String {
    "127.0.0.1".into()
}
fn d_port() -> u16 {
    502
}
fn d_unit() -> u8 {
    1
}
fn d_timeout() -> u64 {
    3000
}
fn d_baud() -> u32 {
    9600
}

#[derive(Deserialize)]
struct TcpCfg {
    #[serde(default = "d_host")]
    host: String,
    #[serde(default = "d_port")]
    port: u16,
    #[serde(default = "d_unit")]
    unit_id: u8,
    #[serde(default = "d_timeout")]
    timeout_ms: u64,
}

#[derive(Deserialize)]
struct RtuCfg {
    path: String,
    #[serde(default = "d_baud")]
    baud: u32,
    #[serde(default)]
    parity: Option<String>,
    #[serde(default = "d_unit")]
    unit_id: u8,
    #[serde(default = "d_timeout")]
    timeout_ms: u64,
}

fn tcp_schema() -> Json {
    json!({
        "type":"object",
        "required":["host"],
        "properties":{
            "host":{"type":"string","title":"IP地址","format":"hostname"},
            "port":{"type":"integer","minimum":1,"maximum":65535,"default":502,"title":"端口号"},
            "unitId":{"type":"integer","minimum":0,"maximum":247,"default":1,"title":"从站地址"},
            "timeoutMs":{"type":"integer","minimum":100,"default":3000,"title":"超时(ms)"}
        }
    })
}

fn rtu_schema() -> Json {
    json!({
        "type":"object",
        "required":["path"],
        "properties":{
            "path":{"type":"string","title":"串口","default":"/dev/ttyUSB0"},
            "baud":{"type":"integer","enum":[1200,2400,4800,9600,19200,38400,57600,115200],"default":9600,"title":"波特率"},
            "parity":{"type":"string","enum":["none","even","odd"],"default":"none","title":"校验位"},
            "unitId":{"type":"integer","minimum":0,"maximum":247,"default":1,"title":"从站地址"},
            "timeoutMs":{"type":"integer","minimum":100,"default":3000,"title":"超时(ms)"}
        }
    })
}

fn meta(name: &str, label: &str, device_schema: Json) -> ProtocolMeta {
    ProtocolMeta {
        name: name.into(),
        label: label.into(),
        kind: Kind::Poll,
        builtin: true,
        device_schema,
        decode_schema: json!({
            "type":"object",
            "properties":{
                "type":{"type":"string","enum":["u16","i16","u32","i32","f32","f64","bit","bool","string"],"default":"u16","title":"类型"},
                "scale":{"type":"number","default":1,"title":"乘系数"},
                "offset":{"type":"number","default":0,"title":"偏移量"},
                "wordOrder":{"type":"string","enum":["big","little"],"default":"big","title":"字序"},
                "bit":{"type":"integer","minimum":0,"maximum":15,"title":"位"},
                "len":{"type":"integer","minimum":1,"maximum":120,"default":2,"title":"字符串长度(寄存器)"}
            }
        }),
        // `Point.address` is still `功能码!寄存器` (e.g. `3!100`); the form shows the two fields
        address: Some(AddressSpec {
            separator: "!".into(),
            label: "功能码 / 寄存器".into(),
            parts: vec![
                PointCol {
                    key: "fc".into(),
                    label: "功能码".into(),
                    widget: "select".into(),
                    // holding registers are what most instruments expose
                    default: "3".into(),
                    options: vec![
                        ("1".into(), "01 线圈".into()),
                        ("2".into(), "02 离散输入".into()),
                        ("3".into(), "03 保持寄存器".into()),
                        ("4".into(), "04 输入寄存器".into()),
                    ],
                    ..Default::default()
                },
                PointCol { key: "register".into(), label: "起始寄存器".into(), widget: "number".into(), default: "0".into(), ..Default::default() },
            ],
        }),
        point_columns: vec![
            PointCol {
                key: "decode.type".into(),
                label: "数据类型".into(),
                widget: "select".into(),
                options: vec![
                    ("u16".into(), "uint16 无符号 16 位".into()),
                    ("i16".into(), "int16 有符号 16 位".into()),
                    ("u32".into(), "uint32 无符号 32 位".into()),
                    ("i32".into(), "int32 有符号 32 位".into()),
                    ("f32".into(), "float32 浮点 32 位".into()),
                    ("f64".into(), "float64 浮点 64 位".into()),
                    ("bit".into(), "bit 寄存器位".into()),
                    ("bool".into(), "bool 开关量".into()),
                    ("string".into(), "string 字符串".into()),
                ],
                ..Default::default()
            },
            PointCol { key: "decode.scale".into(), label: "乘系数".into(), widget: "number".into(), description: "1".into(), ..Default::default() },
            PointCol { key: "decode.offset".into(), label: "偏移量".into(), widget: "number".into(), description: "0".into(), ..Default::default() },
            // 32/64-bit values and bit/string access need these; they would be unreachable from a
            // form built only from the table columns
            PointCol {
                key: "decode.wordOrder".into(),
                label: "字序".into(),
                widget: "select".into(),
                form_only: true,
                description: "32/64 位类型有效".into(),
                options: vec![("big".into(), "高字在前（ABCD）".into()), ("little".into(), "低字在前（CDAB）".into())],
                ..Default::default()
            },
            PointCol { key: "decode.bit".into(), label: "位".into(), widget: "number".into(), form_only: true, description: "0-15".into(), ..Default::default() },
            PointCol { key: "decode.len".into(), label: "字符串长度".into(), widget: "number".into(), form_only: true, ..Default::default() },
            PointCol { key: "decode.count".into(), label: "寄存器数量".into(), widget: "number".into(), form_only: true, description: "留空按数据类型".into(), ..Default::default() },
            PointCol { key: "unit".into(), label: "单位".into(), widget: "input".into(), ..Default::default() },
        ],
        doc: Doc {
            title: Some("Modbus 地址格式".into()),
            body_md: Some(
                "地址写作 `功能码!寄存器`：`3!100` 保持寄存器、`4!100` 输入寄存器、`0!5` 线圈、`1!5` 离散输入。\n\n\
                 从站地址填在设备的「从站地址」里。RTU 总线上多个从站共用一条串口时，每个从站建一个设备，串口路径填一样的即可。"
                    .into(),
            ),
            ..Default::default()
        },
    }
}

/// Parse `"fc!reg"`. Anything else is an error — never silently fall back to register 0.
pub fn parse_address(a: &str) -> Result<(u8, u16)> {
    let (fc, reg) = a
        .split_once('!')
        .ok_or_else(|| Error::msg(format!("地址 {a:?} 应为 功能码!寄存器，如 3!100")))?;
    let fc: u8 = fc
        .trim()
        .parse()
        .map_err(|_| Error::msg(format!("地址 {a:?} 功能码非法")))?;
    let reg: u16 = reg
        .trim()
        .parse()
        .map_err(|_| Error::msg(format!("地址 {a:?} 寄存器非法")))?;
    if fc > 4 {
        return Err(Error::msg(format!("地址 {a:?} 功能码应为 0-4")));
    }
    Ok((fc, reg))
}

pub struct ModbusTcp {
    meta: ProtocolMeta,
}

impl ModbusTcp {
    pub fn new() -> Self {
        // remove the RTU-only default from the shared schema
        Self {
            meta: meta("modbus-tcp", "Modbus TCP", tcp_schema()),
        }
    }
}

impl Default for ModbusTcp {
    fn default() -> Self {
        Self::new()
    }
}

pub struct ModbusRtu {
    meta: ProtocolMeta,
    /// one Context per serial path, shared by every slave on that bus
    pool: RwLock<BTreeMap<String, Arc<Mutex<Context>>>>,
}

impl ModbusRtu {
    pub fn new() -> Self {
        Self {
            meta: meta("modbus-rtu", "Modbus RTU", rtu_schema()),
            pool: RwLock::new(BTreeMap::new()),
        }
    }
}

impl Default for ModbusRtu {
    fn default() -> Self {
        Self::new()
    }
}

struct ModbusSession {
    ctx: Arc<Mutex<Context>>,
    /// RTU: slave to select before each request
    slave: Option<u8>,
    timeout: Duration,
}

#[derive(Clone, Copy)]
struct Item<'a> {
    p: &'a Point,
    reg: u16,
    n: u16,
}

fn chunk(items: Vec<Item<'_>>, max_span: u16, max_gap: u16) -> Vec<Vec<Item<'_>>> {
    let mut out: Vec<Vec<Item>> = Vec::new();
    for it in items {
        match out.last_mut() {
            Some(cur) => {
                let end = cur.last().map(|l| l.reg + l.n).unwrap_or(0);
                let fits = it.reg >= end
                    && it.reg - end <= max_gap
                    && it.reg + it.n - cur[0].reg <= max_span;
                if fits {
                    cur.push(it);
                } else {
                    out.push(vec![it]);
                }
            }
            None => out.push(vec![it]),
        }
    }
    out
}

fn plan(points: &[Point]) -> Result<Vec<(u8, Vec<Item<'_>>)>> {
    let mut by_fc: BTreeMap<u8, Vec<Item>> = BTreeMap::new();
    for p in points {
        let (fc, reg) = parse_address(&p.address)?;
        let ty = p.decode.get("type").and_then(Json::as_str).unwrap_or("u16");
        let n = if fc <= 1 {
            1
        } else {
            word_count(ty, &p.decode) as u16
        };
        by_fc.entry(fc).or_default().push(Item { p, reg, n });
    }
    let mut plan = Vec::new();
    for (fc, mut items) in by_fc {
        items.sort_by_key(|i| i.reg);
        let (span, gap) = if fc <= 1 {
            (MAX_COILS, MAX_COIL_GAP)
        } else {
            (MAX_REGS, MAX_GAP)
        };
        for c in chunk(items, span, gap) {
            plan.push((fc, c));
        }
    }
    Ok(plan)
}

/// tokio-modbus 0.17 returns `Result<Result<T, ExceptionCode>, Error>`:
/// outer `Err` = link problem, inner `Err` = the slave answered with an exception.
fn flatten<T>(r: tokio_modbus::Result<T>) -> std::result::Result<T, String> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(exc)) => Err(format!("Modbus 异常: {exc:?}")),
        Err(e) => Err(e.to_string()),
    }
}

#[async_trait]
impl Session for ModbusSession {
    async fn read(&self, points: &[Point]) -> Vec<Sample> {
        let plan = match plan(points) {
            Ok(p) => p,
            Err(e) => {
                return points
                    .iter()
                    .map(|p| Sample::err(p.id, e.to_string()))
                    .collect()
            }
        };
        let mut out: BTreeMap<i64, Sample> = BTreeMap::new();
        for (fc, items) in plan {
            let start = items[0].reg;
            let cnt = items
                .last()
                .map(|i| i.reg + i.n - start)
                .unwrap_or(1)
                .max(1);
            let fut = async {
                let mut ctx = self.ctx.lock().await;
                if let Some(s) = self.slave {
                    ctx.set_slave(Slave(s));
                }
                let r = match fc {
                    0 => ctx.read_coils(start, cnt).await.map(|i| i.map(Res::Bits)),
                    1 => ctx
                        .read_discrete_inputs(start, cnt)
                        .await
                        .map(|i| i.map(Res::Bits)),
                    3 => ctx
                        .read_holding_registers(start, cnt)
                        .await
                        .map(|i| i.map(Res::Words)),
                    _ => ctx
                        .read_input_registers(start, cnt)
                        .await
                        .map(|i| i.map(Res::Words)),
                };
                flatten(r)
            };
            let outcome: std::result::Result<Res, String> =
                match tokio::time::timeout(self.timeout, fut).await {
                    Ok(r) => r,
                    Err(_) => Err(Error::Timeout(self.timeout.as_millis() as u64).to_string()),
                };
            match outcome {
                Ok(Res::Words(w)) => {
                    for it in &items {
                        let off = (it.reg - start) as usize;
                        let s = match w.get(off..off + it.n as usize) {
                            Some(ws) => words_to_value(ws, &it.p.decode)
                                .map(|v| Sample::ok(it.p.id, v))
                                .unwrap_or_else(|e| Sample::err(it.p.id, e.to_string())),
                            None => Sample::err(it.p.id, "寄存器数量不足"),
                        };
                        out.insert(it.p.id, s);
                    }
                }
                Ok(Res::Bits(b)) => {
                    for it in &items {
                        let off = (it.reg - start) as usize;
                        out.insert(
                            it.p.id,
                            match b.get(off) {
                                Some(v) => Sample::ok(it.p.id, Value::Bool(*v)),
                                None => Sample::err(it.p.id, "线圈数量不足"),
                            },
                        );
                    }
                }
                Err(msg) => {
                    tracing::debug!(fc, start, cnt, "modbus read failed: {msg}");
                    for it in &items {
                        out.insert(it.p.id, Sample::err(it.p.id, msg.clone()));
                    }
                }
            }
        }
        points
            .iter()
            .map(|p| {
                out.remove(&p.id)
                    .unwrap_or_else(|| Sample::err(p.id, "未读取"))
            })
            .collect()
    }

    async fn write(&self, point: &Point, value: Value) -> Result<Value> {
        let (fc, reg) = parse_address(&point.address)?;
        if !point.rw.write() {
            return Err(Error::msg("点位为只读"));
        }
        if fc == 1 {
            return Err(Error::msg("离散输入只能读"));
        }
        let ty = point
            .decode
            .get("type")
            .and_then(Json::as_str)
            .unwrap_or("u16");
        let on = value.as_f64().unwrap_or(0.0) != 0.0;
        let words = if fc == 0 || matches!(ty, "bool" | "bit") {
            None
        } else {
            Some(value_to_words(value.clone(), &point.decode)?)
        };
        let fut = async {
            let mut ctx = self.ctx.lock().await;
            if let Some(s) = self.slave {
                ctx.set_slave(Slave(s));
            }
            let r = match (fc, &words) {
                (0, _) => ctx.write_single_coil(reg, on).await,
                (_, None) => ctx.write_single_coil(reg, on).await,
                (_, Some(w)) if w.len() == 1 => ctx.write_single_register(reg, w[0]).await,
                (_, Some(w)) => ctx.write_multiple_registers(reg, w).await,
            };
            flatten(r)
        };
        tokio::time::timeout(self.timeout, fut)
            .await
            .map_err(|_| Error::Timeout(self.timeout.as_millis() as u64))?
            .map_err(Error::msg)?;
        Ok(value)
    }

    async fn ping(&self) -> Result<()> {
        let fut = async {
            let mut ctx = self.ctx.lock().await;
            if let Some(s) = self.slave {
                ctx.set_slave(Slave(s));
            }
            ctx.read_coils(0, 1).await
        };
        match tokio::time::timeout(self.timeout, fut).await {
            // data or a Modbus exception: the slave answered, the link is alive
            Ok(Ok(_)) => Ok(()),
            // only transport (I/O) failures mean the link is down
            Ok(Err(tokio_modbus::Error::Transport(e))) => Err(Error::msg(e.to_string())),
            Ok(Err(e)) => Err(Error::msg(e.to_string())),
            Err(_) => Err(Error::Timeout(self.timeout.as_millis() as u64)),
        }
    }
}

enum Res {
    Words(Vec<u16>),
    Bits(Vec<bool>),
}

#[async_trait]
impl Protocol for ModbusTcp {
    fn meta(&self) -> &ProtocolMeta {
        &self.meta
    }

    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>> {
        let cfg: TcpCfg =
            serde_json::from_value(dev.config.clone()).map_err(|e| Error::Config(e.to_string()))?;
        let addr: std::net::SocketAddr = tokio::net::lookup_host((cfg.host.as_str(), cfg.port))
            .await
            .map_err(|e| Error::msg(format!("解析 {} 失败: {e}", cfg.host)))?
            .next()
            .ok_or_else(|| Error::msg("no address"))?;
        let ctx = tokio_modbus::client::tcp::connect_slave(addr, Slave(cfg.unit_id))
            .await
            .map_err(|e| Error::msg(format!("连接 {addr} 失败: {e}")))?;
        tracing::info!(device = %dev.name, %addr, "modbus-tcp connected");
        Ok(Arc::new(ModbusSession {
            ctx: Arc::new(Mutex::new(ctx)),
            slave: None,
            timeout: Duration::from_millis(cfg.timeout_ms),
        }))
    }
}

#[async_trait]
impl Protocol for ModbusRtu {
    fn meta(&self) -> &ProtocolMeta {
        &self.meta
    }

    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>> {
        let cfg: RtuCfg =
            serde_json::from_value(dev.config.clone()).map_err(|e| Error::Config(e.to_string()))?;
        let ctx = {
            let pool = self.pool.read().await;
            pool.get(&cfg.path).cloned()
        };
        let ctx = match ctx {
            Some(c) => c,
            None => {
                let builder = tokio_serial::new(&cfg.path, cfg.baud);
                let mut port = tokio_serial::SerialStream::open(&builder)
                    .map_err(|e| Error::msg(format!("打开串口 {} 失败: {e}", cfg.path)))?;
                use tokio_serial::SerialPort;
                let parity = match cfg.parity.as_deref() {
                    Some("even") => tokio_serial::Parity::Even,
                    Some("odd") => tokio_serial::Parity::Odd,
                    _ => tokio_serial::Parity::None,
                };
                port.set_parity(parity)
                    .map_err(|e| Error::msg(format!("设置串口校验位失败: {e}")))?;
                let ctx = tokio_modbus::client::rtu::attach_slave(port, Slave(cfg.unit_id));
                let ctx = Arc::new(Mutex::new(ctx));
                self.pool
                    .write()
                    .await
                    .insert(cfg.path.clone(), ctx.clone());
                tracing::info!(device = %dev.name, path = %cfg.path, baud = cfg.baud, "modbus-rtu attached");
                ctx
            }
        };
        Ok(Arc::new(ModbusSession {
            ctx,
            slave: Some(cfg.unit_id),
            timeout: Duration::from_millis(cfg.timeout_ms),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(id: i64, addr: &str, ty: &str) -> Point {
        Point {
            id,
            group_id: 1,
            name: format!("p{id}"),
            address: addr.into(),
            rw: Rw::R,
            decode: json!({"type":ty}),
            unit: None,
            description: None,
        }
    }

    #[test]
    fn address_is_strict() {
        assert_eq!(parse_address("3!100").unwrap(), (3, 100));
        assert!(parse_address("40001").is_err());
        assert!(parse_address("7!1").is_err());
        assert!(parse_address("3!x").is_err());
    }

    #[test]
    fn chunking_coalesces_contiguous_and_splits_far() {
        // holding: 0(u16),1(u16),2(u32 → 2 regs) | 10 | 40   (gap > 4 starts a new request)
        let pts = vec![
            pt(1, "3!0", "u16"),
            pt(2, "3!1", "u16"),
            pt(3, "3!2", "u32"),
            pt(4, "3!10", "u16"),
            pt(5, "3!40", "u16"),
        ];
        let chunks = plan(&pts).unwrap();
        assert_eq!(chunks.len(), 3);
        let ids = |c: &Vec<Item>| c.iter().map(|i| i.p.id).collect::<Vec<_>>();
        assert_eq!(chunks[0].0, 3);
        assert_eq!(ids(&chunks[0].1), vec![1, 2, 3], "contiguous 0..4 coalesced");
        assert_eq!(ids(&chunks[1].1), vec![4]);
        assert_eq!(ids(&chunks[2].1), vec![5]);
        // a 2-register gap is tolerated and merged
        let pts = vec![pt(1, "3!0", "u16"), pt(2, "3!5", "u16")];
        assert_eq!(plan(&pts).unwrap().len(), 1);
    }

    #[test]
    fn coils_and_registers_separate() {
        let pts = vec![pt(1, "0!0", "bool"), pt(2, "3!0", "u16")];
        let chunks = plan(&pts).unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(
            chunks.iter().map(|(fc, _)| *fc).collect::<Vec<_>>(),
            vec![0, 3]
        );
    }
}
