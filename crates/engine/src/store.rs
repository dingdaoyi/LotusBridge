//! Row loaders shared by the engine and the API. `FromRow` derives can't live in `lotus-core`
//! (no sqlx there), and `config` / `decode` / `rw` need text → JSON / enum mapping anyway.
use lotus_core::{Device, Error, Group, Point, Result, Rw};
use serde_json::Value as Json;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// sqlx errors → core Error (no `From` across crates; map explicitly).
pub fn err<E: std::fmt::Display>(e: E) -> Error {
    Error::msg(e.to_string())
}

pub fn json_col(row: &SqliteRow, col: &str) -> Json {
    row.try_get::<Option<String>, _>(col)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Json::Null)
}

fn text(row: &SqliteRow, col: &str) -> String {
    row.try_get::<Option<String>, _>(col)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn opt(row: &SqliteRow, col: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(col)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

fn flag(row: &SqliteRow, col: &str) -> bool {
    row.try_get::<Option<i64>, _>(col)
        .ok()
        .flatten()
        .unwrap_or(1)
        != 0
}

pub fn parse_rw(s: &str) -> Rw {
    match s {
        "w" => Rw::W,
        "rw" => Rw::Rw,
        _ => Rw::R,
    }
}

pub fn device(row: &SqliteRow) -> Result<Device> {
    Ok(Device {
        id: row.try_get("id").map_err(err)?,
        name: text(row, "name"),
        protocol: text(row, "protocol"),
        config: json_col(row, "config"),
        enabled: flag(row, "enabled"),
    })
}

pub fn group(row: &SqliteRow) -> Result<Group> {
    Ok(Group {
        id: row.try_get("id").map_err(err)?,
        device_id: row.try_get("device_id").map_err(err)?,
        name: text(row, "name"),
        interval_ms: row
            .try_get::<Option<i64>, _>("interval_ms")
            .map_err(err)?
            .unwrap_or(5000),
        timeout_ms: row
            .try_get::<Option<i64>, _>("timeout_ms")
            .map_err(err)?
            .unwrap_or(3000),
        enabled: flag(row, "enabled"),
    })
}

pub fn point(row: &SqliteRow) -> Result<Point> {
    Ok(Point {
        id: row.try_get("id").map_err(err)?,
        group_id: row.try_get("group_id").map_err(err)?,
        name: text(row, "name"),
        address: text(row, "address"),
        rw: parse_rw(&text(row, "rw")),
        decode: json_col(row, "decode"),
        unit: opt(row, "unit"),
        description: opt(row, "description"),
    })
}

macro_rules! loader {
    ($fn:ident, $map:ident, $t:ty, $sql:literal) => {
        pub async fn $fn(db: &SqlitePool) -> Result<Vec<$t>> {
            let rows = sqlx::query($sql)
                .fetch_all(db)
                .await
                .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
            rows.iter().map($map).collect()
        }
    };
}

loader!(
    all_devices,
    device,
    Device,
    "SELECT * FROM device ORDER BY id"
);
loader!(
    all_groups,
    group,
    Group,
    "SELECT * FROM point_group ORDER BY id"
);
loader!(all_points, point, Point, "SELECT * FROM point ORDER BY id");

pub async fn device_by_id(db: &SqlitePool, id: i64) -> Result<Option<Device>> {
    let row = sqlx::query("SELECT * FROM device WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    row.as_ref().map(device).transpose()
}

pub async fn group_by_id(db: &SqlitePool, id: i64) -> Result<Option<Group>> {
    let row = sqlx::query("SELECT * FROM point_group WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    row.as_ref().map(group).transpose()
}

pub async fn point_by_id(db: &SqlitePool, id: i64) -> Result<Option<Point>> {
    let row = sqlx::query("SELECT * FROM point WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    row.as_ref().map(point).transpose()
}

pub async fn points_of_group(db: &SqlitePool, group_id: i64) -> Result<Vec<Point>> {
    let rows = sqlx::query("SELECT * FROM point WHERE group_id = ? ORDER BY id")
        .bind(group_id)
        .fetch_all(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    rows.iter().map(point).collect()
}

/// Point counts per group, for list views.
pub async fn point_counts(db: &SqlitePool) -> Result<std::collections::HashMap<i64, i64>> {
    let rows = sqlx::query("SELECT group_id, COUNT(*) AS n FROM point GROUP BY group_id")
        .fetch_all(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    Ok(rows
        .iter()
        .map(|r| {
            (
                r.try_get::<i64, _>("group_id").unwrap_or(0),
                r.try_get::<i64, _>("n").unwrap_or(0),
            )
        })
        .collect())
}
