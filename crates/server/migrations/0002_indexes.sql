-- SQLite only indexes primary keys: these foreign-key columns drive list pages and alarm lookups.
CREATE INDEX IF NOT EXISTS point_group_idx ON point (group_id);
CREATE INDEX IF NOT EXISTS sink_group_sink_idx ON sink_group (sink_id);
CREATE INDEX IF NOT EXISTS alarm_rule_point_idx ON alarm_rule (point_id);
