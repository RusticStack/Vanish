//! The digest a client and the server compare instead of the value it stands for.

use std::fmt::Write as _;

use serde_json::Value;

/// FNV-1a 64 over the UTF-16 code units of the canonical JSON of `value`, as 16 hex digits.
#[must_use]
pub fn canonical_json_digest(value: &Value) -> String {
    let mut json = String::new();
    canonical(value, &mut json);
    let hash = json
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// `JSON.stringify` with object keys in UTF-16 order. Writing to a `String` cannot fail.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => {
            let _ = write!(out, "{value}");
        }
        Value::Number(number) => js_number(number.as_f64().unwrap_or(f64::NAN), out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(object) => {
            let mut entries: Vec<_> = object.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{}:", Value::from(key.as_str()));
                canonical(item, out);
            }
            out.push('}');
        }
    }
}

/// ECMAScript's `Number.prototype.toString`, which is how JSON writes a number.
fn js_number(number: f64, out: &mut String) {
    if !number.is_finite() {
        out.push_str("null");
        return;
    }
    if number == 0.0 {
        out.push('0');
        return;
    }
    if number < 0.0 {
        out.push('-');
    }
    // The shortest digits that round-trip, as "d.ddde<exponent>".
    let scientific = format!("{:e}", number.abs());
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return;
    };
    let digits = mantissa.replace('.', "");
    let count = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    // The position of the decimal point, counted from the first digit.
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    let zeros = |length: i32| std::iter::repeat_n('0', usize::try_from(length).unwrap_or(0));
    if count <= point && point <= 21 {
        out.push_str(&digits);
        out.extend(zeros(point - count));
    } else if 0 < point && point <= 21 {
        let (whole, fraction) = digits.split_at(usize::try_from(point).unwrap_or(0));
        let _ = write!(out, "{whole}.{fraction}");
    } else if -6 < point && point <= 0 {
        out.push_str("0.");
        out.extend(zeros(-point));
        out.push_str(&digits);
    } else {
        let _ = write!(out, "{}e{:+}", mantissa, point - 1);
    }
}
