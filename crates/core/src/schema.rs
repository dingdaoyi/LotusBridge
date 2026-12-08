//! JSON Schema validation for protocol-owned config blobs (device.config, point.decode).
use crate::{Error, Result};
use jsonschema::validator_for;
use serde_json::Value as Json;

/// Validate `value` against `schema`. A missing/non-object schema means "no validation".
/// `what` names the field for error messages, e.g. `"设备配置"`.
pub fn validate(schema: &Json, value: &Json, what: &str) -> Result<()> {
    if !schema.is_object() {
        return Ok(());
    }
    let v = validator_for(schema)
        .map_err(|e| Error::Config(format!("invalid schema for {what}: {e}")))?;
    let errs: Vec<String> = v
        .iter_errors(value)
        .map(|e| {
            let path = e.instance_path().to_string();
            if path.is_empty() {
                e.to_string()
            } else {
                format!("{path}: {e}")
            }
        })
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Config(format!("{what}: {}", errs.join("; "))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_and_reports_path() {
        let schema = json!({"type":"object","required":["host"],"properties":{"host":{"type":"string"},"port":{"type":"integer","minimum":1}}});
        assert!(validate(&schema, &json!({"host":"1.2.3.4","port":502}), "cfg").is_ok());
        let e = validate(&schema, &json!({"port":0}), "cfg")
            .unwrap_err()
            .to_string();
        assert!(e.contains("host"), "{e}");
        assert!(e.contains("port"), "{e}");
        assert!(validate(&json!(null), &json!({"x":1}), "cfg").is_ok());
    }
}
