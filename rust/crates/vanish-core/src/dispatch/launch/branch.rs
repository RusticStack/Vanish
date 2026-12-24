//! Names of the branches a launch makes (`packages/shared/src/git.ts`).

const PREFIX: &str = "t3";

/// A name that stands until a better one is generated.
pub(super) fn temporary() -> String {
    format!("{PREFIX}/{}", random_hex(4))
}

#[expect(
    clippy::expect_used,
    reason = "nothing works without the system's random numbers"
)]
pub(super) fn random_hex(bytes: usize) -> String {
    let mut raw = vec![0_u8; bytes];
    getrandom::fill(&mut raw).expect("the system has no random numbers");
    raw.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_hex_token(token: &str) -> bool {
    token.len() == 8
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_uuid_v4(token: &str) -> bool {
    let parts: Vec<&str> = token.split('-').collect();
    parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|part| {
            part.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        && parts[2].starts_with('4')
        && parts[3].starts_with(['8', '9', 'a', 'b'])
}

pub(super) fn is_temporary(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    if let Some(token) = name.strip_prefix("t3code") {
        return token.is_empty()
            || token.strip_prefix(['-', '/']).is_some_and(is_hex_token)
            || token.strip_prefix('/').is_some_and(is_uuid_v4);
    }
    name.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_prefix(['-', '/']))
        .is_some_and(is_hex_token)
}

/// An existing `t3` branch blocks nested refs.
pub(super) fn flatten_temporary(name: &str) -> String {
    let normalized = name.trim().to_lowercase();
    let start = normalized.find(['-', '/']).map_or(0, |at| at + 1);
    let token: String = normalized[start..].chars().take(8).collect();
    format!("{PREFIX}-{token}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_names_are_told_from_named_ones() {
        assert!(is_temporary(&temporary()));
        assert!(is_temporary("t3code/0a1b2c3d"));
        assert!(!is_temporary("t3/feature"));
        assert_eq!(flatten_temporary("t3/0a1b2c3d"), "t3-0a1b2c3d");
    }
}
