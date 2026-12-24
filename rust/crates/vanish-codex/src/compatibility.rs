//! Which Codex versions this release works with.

/// The versions to recommend.
pub const RECOMMENDED_VERSIONS: &str = ">=0.159.0";

/// How a Codex version works with this release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
    Supported,
    /// Older than the supported range: it may work.
    Unsupported,
    /// Known not to work: no session opens on it.
    Broken,
    /// Not a plain `X.Y.Z`, such as a prerelease or a build.
    Unknown,
}

/// Rates the version Codex reports.
#[must_use]
pub fn compatibility(version: &str) -> Compatibility {
    let version = version.strip_prefix('v').unwrap_or(version);
    let numbers: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    match numbers.as_deref() {
        Some([0, ..149, _]) => Compatibility::Broken,
        Some([0, 149..156, _]) => Compatibility::Unsupported,
        Some([_, _, _]) => Compatibility::Supported,
        _ => Compatibility::Unknown,
    }
}

/// What to tell the user about a version that does not work.
#[must_use]
pub fn broken_version(version: &str) -> Option<String> {
    (compatibility(version) == Compatibility::Broken).then(|| {
        format!(
            "Codex {version} does not work with this Vanish release. Update Codex to \
             {RECOMMENDED_VERSIONS}, then retry."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_versions() {
        let cases = [
            ("0.144.3", Compatibility::Broken),
            ("0.149.0", Compatibility::Unsupported),
            ("0.155.9", Compatibility::Unsupported),
            ("v0.156.0", Compatibility::Supported),
            ("1.0.0", Compatibility::Supported),
            ("0.163.0-alpha.1", Compatibility::Unknown),
        ];
        for (version, expected) in cases {
            assert_eq!(compatibility(version), expected, "{version}");
        }
    }
}
