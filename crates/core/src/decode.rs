//! Protocol-agnostic decoding helpers shared by drivers (and unit-tested once here).
use crate::{Error, Result, Value};
use serde_json::Value as Json;

fn f(d: &Json, key: &str, default: f64) -> f64 {
    d.get(key).and_then(Json::as_f64).unwrap_or(default)
}

/// `raw * scale + offset` (`scale` default 1, `offset` default 0).
pub fn apply_number(raw: f64, d: &Json) -> f64 {
    // scale is a decimal factor (0.1, 0.01…): round away binary-float noise such as 30.200000000000003
    ((raw * f(d, "scale", 1.0) + f(d, "offset", 0.0)) * 1e6).round() / 1e6
}

/// Integers stay `Int` so the UI shows `12` not `12.0`.
pub fn num_round(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        Value::Int(x as i64)
    } else {
        Value::Float(x)
    }
}

fn pair(words: &[u16], little: bool) -> Result<[u16; 2]> {
    let a = *words
        .first()
        .ok_or_else(|| Error::msg("need 2 registers, got 0"))?;
    let b = *words
        .get(1)
        .ok_or_else(|| Error::msg("need 2 registers, got 1"))?;
    Ok(if little { [b, a] } else { [a, b] })
}

fn quad(words: &[u16], little: bool) -> Result<[u16; 4]> {
    if words.len() < 4 {
        return Err(Error::msg(format!("need 4 registers, got {}", words.len())));
    }
    let w = [words[0], words[1], words[2], words[3]];
    Ok(if little { [w[3], w[2], w[1], w[0]] } else { w })
}

/// How many 16-bit registers `decode.type` occupies.
/// Registers one point occupies. `count`, when given, is a floor: devices that only answer
/// block reads can be told to fetch more registers than the type needs (extras are ignored).
pub fn word_count(ty: &str, d: &Json) -> usize {
    let need = match ty {
        "u32" | "i32" | "f32" => 2,
        "f64" => 4,
        "string" => d.get("len").and_then(Json::as_u64).unwrap_or(2).clamp(1, 120) as usize,
        _ => 1,
    };
    let want = d.get("count").and_then(Json::as_u64).unwrap_or(0).clamp(1, 120) as usize;
    need.max(want)
}

/// Decode raw Modbus registers into a `Value` using
/// `{type: u16|i16|u32|i32|f32|f64|bit|bool|string, scale?, offset?, wordOrder?: big|little, bit?, len?}`.
pub fn words_to_value(words: &[u16], d: &Json) -> Result<Value> {
    let ty = d.get("type").and_then(Json::as_str).unwrap_or("u16");
    let little = d.get("wordOrder").and_then(Json::as_str) == Some("little");
    let first = *words.first().ok_or_else(|| Error::msg("no registers"))?;
    let num = match ty {
        "bool" | "bit" => {
            let bit = d.get("bit").and_then(Json::as_u64).unwrap_or(0) as u32;
            return Ok(Value::Bool((first >> bit) & 1 == 1));
        }
        "string" => {
            let s: String = words
                .iter()
                .flat_map(|w| w.to_be_bytes())
                .take_while(|b| *b != 0)
                .map(|b| b as char)
                .collect();
            return Ok(Value::Text(s));
        }
        "u16" => first as f64,
        "i16" => first as i16 as f64,
        "u32" => {
            let [a, b] = pair(words, little)?;
            (((a as u32) << 16) | b as u32) as f64
        }
        "i32" => {
            let [a, b] = pair(words, little)?;
            ((((a as u32) << 16) | b as u32) as i32) as f64
        }
        "f32" => {
            let [a, b] = pair(words, little)?;
            f32::from_bits(((a as u32) << 16) | b as u32) as f64
        }
        "f64" => {
            let q = quad(words, little)?;
            let bits =
                (q[0] as u64) << 48 | (q[1] as u64) << 32 | (q[2] as u64) << 16 | q[3] as u64;
            f64::from_bits(bits)
        }
        other => return Err(Error::msg(format!("unknown decode.type {other:?}"))),
    };
    Ok(num_round(apply_number(num, d)))
}

/// Encode a `Value` back to Modbus registers (inverse of `words_to_value` for numeric types).
pub fn value_to_words(v: Value, d: &Json) -> Result<Vec<u16>> {
    let ty = d.get("type").and_then(Json::as_str).unwrap_or("u16");
    let little = d.get("wordOrder").and_then(Json::as_str) == Some("little");
    let two = |bits: u32| -> Vec<u16> {
        let hi = (bits >> 16) as u16;
        let lo = bits as u16;
        if little {
            vec![lo, hi]
        } else {
            vec![hi, lo]
        }
    };
    match ty {
        "bool" | "bit" => Ok(vec![(v.as_f64().unwrap_or(0.0) != 0.0) as u16]),
        "u16" | "i16" => Ok(vec![v.as_f64().unwrap_or(0.0) as i64 as u16]),
        "u32" | "i32" => Ok(two(v.as_f64().unwrap_or(0.0) as i64 as u32)),
        "f32" => Ok(two((v.as_f64().unwrap_or(0.0) as f32).to_bits())),
        "f64" => {
            let b = v.as_f64().unwrap_or(0.0).to_bits();
            let w = [
                (b >> 48) as u16,
                (b >> 32) as u16,
                (b >> 16) as u16,
                b as u16,
            ];
            Ok(if little {
                vec![w[3], w[2], w[1], w[0]]
            } else {
                w.to_vec()
            })
        }
        "string" => {
            let n = word_count(ty, d);
            let mut out = vec![0u16; n];
            for (i, ch) in v.to_string().chars().take(n * 2).enumerate() {
                let b = ch as u16;
                out[i / 2] |= if i % 2 == 0 { b << 8 } else { b };
            }
            Ok(out)
        }
        other => Err(Error::msg(format!("unknown decode.type {other:?}"))),
    }
}

/// Dotted JSON path: `""` = whole document, `"data.temp"`, `"list.0.x"`.
pub fn json_path<'a>(v: &'a Json, path: &str) -> Option<&'a Json> {
    path.split('.').try_fold(v, |acc, k| match acc {
        Json::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
        other => other.get(k),
    })
}

/// Coerce JSON into a `Value` with an expected `type`: `number` | `boolean` | `string` | `auto`.
pub fn coerce(j: Json, ty: &str) -> Result<Value> {
    match ty {
        "" | "auto" => Value::from_json(j).ok_or_else(|| Error::msg("value is not a scalar")),
        "number" => match j {
            Json::Number(n) => Value::from_json(Json::Number(n)),
            Json::String(s) => s.trim().parse::<f64>().ok().map(num_round),
            _ => None,
        }
        .ok_or_else(|| Error::msg("not a number")),
        "boolean" => match j {
            Json::Bool(b) => Some(b),
            Json::Number(n) => Some(n.as_f64() != Some(0.0)),
            Json::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "on" => Some(true),
                "false" | "0" | "off" => Some(false),
                _ => None,
            },
            _ => None,
        }
        .map(Value::Bool)
        .ok_or_else(|| Error::msg("not a boolean")),
        "string" => Ok(Value::Text(match j {
            Json::String(s) => s,
            other => other.to_string(),
        })),
        other => Err(Error::msg(format!("unknown decode.type {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scale_offset_keep_int() {
        let d = json!({"type":"i16","scale":0.1});
        assert_eq!(words_to_value(&[123], &d).unwrap(), Value::Float(12.3));
        let d = json!({"type":"u16","scale":2});
        assert_eq!(words_to_value(&[5], &d).unwrap(), Value::Int(10));
        let d = json!({"type":"i16","offset":-100});
        assert_eq!(words_to_value(&[150u16, 0], &d).unwrap(), Value::Int(50));
    }

    #[test]
    fn signed_and_wide() {
        assert_eq!(
            words_to_value(&[0xFFFF], &json!({"type":"i16"})).unwrap(),
            Value::Int(-1)
        );
        assert_eq!(
            words_to_value(&[0x0001, 0x86A0], &json!({"type":"u32"})).unwrap(),
            Value::Int(100000)
        );
        assert_eq!(
            words_to_value(
                &[0x86A0, 0x0001],
                &json!({"type":"u32","wordOrder":"little"})
            )
            .unwrap(),
            Value::Int(100000)
        );
        // f32 25.5 = 0x41CC0000
        assert_eq!(
            words_to_value(&[0x41CC, 0x0000], &json!({"type":"f32"})).unwrap(),
            Value::Float(25.5)
        );
        assert!(words_to_value(&[1], &json!({"type":"i32"}))
            .unwrap_err()
            .to_string()
            .contains("2 registers"));
    }

    #[test]
    fn bit_and_string() {
        assert_eq!(
            words_to_value(&[0b1010], &json!({"type":"bit","bit":3})).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            words_to_value(&[0b1010], &json!({"type":"bit","bit":0})).unwrap(),
            Value::Bool(false)
        );
        let s = words_to_value(&[0x4142, 0x4300], &json!({"type":"string","len":2})).unwrap();
        assert_eq!(s, Value::Text("ABC".into()));
    }

    #[test]
    fn words_roundtrip() {
        for d in [
            json!({"type":"u16"}),
            json!({"type":"i32"}),
            json!({"type":"f32","wordOrder":"little"}),
            json!({"type":"f64"}),
        ] {
            let v = match d["type"].as_str().unwrap() {
                "u16" => Value::Int(7),
                "i32" => Value::Int(-12345),
                "f32" => Value::Float(3.5),
                _ => Value::Float(2.25),
            };
            let w = value_to_words(v.clone(), &d).unwrap();
            assert_eq!(w.len(), word_count(d["type"].as_str().unwrap(), &d));
            assert_eq!(words_to_value(&w, &d).unwrap(), v, "{d}");
        }
    }

    #[test]
    fn json_path_and_coerce() {
        let doc = json!({"data":{"temp":"25.6","on":1},"list":[{"x":false}]});
        assert_eq!(
            coerce(json_path(&doc, "data.temp").unwrap().clone(), "number").unwrap(),
            Value::Float(25.6)
        );
        assert_eq!(
            coerce(json_path(&doc, "data.on").unwrap().clone(), "boolean").unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            coerce(json_path(&doc, "list.0.x").unwrap().clone(), "auto").unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            coerce(json!({"a":1}), "string").unwrap(),
            Value::Text("{\"a\":1}".into())
        );
        assert!(coerce(json!({"a":1}), "number").is_err());
        assert!(json_path(&doc, "data.nope").is_none());
    }
}

#[cfg(test)]
mod scale_noise {
    use super::*;

    #[test]
    fn decimal_scale_has_no_float_tail() {
        assert_eq!(num_round(apply_number(302.0, &serde_json::json!({ "scale": 0.1 }))), Value::Float(30.2));
        assert_eq!(num_round(apply_number(45.0, &serde_json::json!({}))), Value::Int(45));
    }
}
