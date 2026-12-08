-- LotusBridge v2 initial schema.
-- device / point_group / point : southbound (设备 / 分组 / 点位)
-- sink / sink_group            : northbound (北向应用)
-- alarm_rule / alarm           : threshold alarms (消息提醒)
-- plugin                       : exec plugins (安装插件)
-- setting                      : key/value runtime settings

CREATE TABLE device (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT NOT NULL UNIQUE,
  protocol   TEXT NOT NULL,
  config     TEXT NOT NULL DEFAULT '{}',
  enabled    INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE point_group (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  device_id   INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
  name        TEXT NOT NULL,
  interval_ms INTEGER NOT NULL DEFAULT 5000,
  timeout_ms  INTEGER NOT NULL DEFAULT 3000,
  enabled     INTEGER NOT NULL DEFAULT 1,
  UNIQUE (device_id, name)
);

CREATE TABLE point (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  group_id    INTEGER NOT NULL REFERENCES point_group(id) ON DELETE CASCADE,
  name        TEXT NOT NULL,
  address     TEXT NOT NULL,
  rw          TEXT NOT NULL DEFAULT 'r' CHECK (rw IN ('r','w','rw')),
  decode      TEXT NOT NULL DEFAULT '{}',
  unit        TEXT,
  description TEXT,
  UNIQUE (group_id, address)
);

CREATE TABLE sink (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  name     TEXT NOT NULL UNIQUE,
  kind     TEXT NOT NULL,
  config   TEXT NOT NULL DEFAULT '{}',
  enabled  INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE sink_group (
  sink_id  INTEGER NOT NULL REFERENCES sink(id) ON DELETE CASCADE,
  group_id INTEGER NOT NULL REFERENCES point_group(id) ON DELETE CASCADE,
  PRIMARY KEY (sink_id, group_id)
);

CREATE TABLE alarm_rule (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  point_id INTEGER NOT NULL REFERENCES point(id) ON DELETE CASCADE,
  level    TEXT NOT NULL DEFAULT 'warning' CHECK (level IN ('info','warning','critical')),
  min      REAL,
  max      REAL,
  for_ms   INTEGER NOT NULL DEFAULT 0,
  message  TEXT,
  enabled  INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE alarm (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  rule_id      INTEGER NOT NULL,
  point_id     INTEGER NOT NULL,
  level        TEXT NOT NULL,
  message      TEXT NOT NULL,
  value        TEXT,
  triggered_at TEXT NOT NULL,
  cleared_at   TEXT,
  acked_at     TEXT
);
CREATE INDEX alarm_point_idx ON alarm (point_id, triggered_at DESC);

CREATE TABLE plugin (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  name     TEXT NOT NULL UNIQUE,
  kind     TEXT NOT NULL CHECK (kind IN ('protocol','sink')),
  command  TEXT NOT NULL,
  manifest TEXT NOT NULL DEFAULT '{}',
  enabled  INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE setting (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
