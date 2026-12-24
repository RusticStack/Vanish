//! The place of a pin an agent sets: above all others, as one the user sets (`pinOrderKey.ts`).

/// A key of this tier sorts before every plain one.
const LEADING: char = '0';

/// The key in the middle between nothing and `key`.
fn before(key: &str) -> String {
    let zeros = key.len() - key.trim_start_matches('a').len();
    let (same, rest) = key.split_at(zeros);
    let digit = rest.bytes().next().map_or(26, |digit| digit - b'a');
    let mut made = same.to_owned();
    if digit > 1 {
        made.push(char::from(b'a' + digit.div_ceil(2)));
    } else if rest.len() > 1 {
        made.push(char::from(b'a' + digit));
    } else {
        made.push_str("an");
    }
    made
}

/// The key above `first`, the smallest in use. `None` when that one is damaged.
pub(crate) fn top_key(first: Option<&str>) -> Option<String> {
    let first = first.unwrap_or_default();
    let plain = first.strip_prefix(LEADING).unwrap_or(first);
    let valid = plain.bytes().all(|byte| byte.is_ascii_lowercase()) && !plain.ends_with('a');
    if !valid || (plain.is_empty() && !first.is_empty()) {
        return None;
    }
    let key = before(plain);
    Some(if first.starts_with(LEADING) {
        format!("{LEADING}{key}")
    } else {
        key
    })
}

#[cfg(test)]
mod tests {
    use super::top_key;

    #[test]
    fn a_new_pin_goes_above_the_first() {
        fn top(first: Option<&str>) -> String {
            top_key(first).unwrap()
        }
        assert_eq!(top(None), "n");
        assert_eq!(top(Some("n")), "h");
        assert_eq!(top(Some("b")), "an");
        assert_eq!(top(Some("bb")), "b");
        assert_eq!(top(Some("an")), "ah");
        assert_eq!(top(Some("0n")), "0h");
        assert_eq!(top_key(Some("na")), None);
        assert_eq!(top_key(Some("N")), None);
        let mut key = top(None);
        for _ in 0..200 {
            let next = top(Some(&key));
            assert!(next < key && !next.ends_with('a'), "{next} {key}");
            key = next;
        }
    }
}
