//! Version comparison on the stable channel: major, minor and patch only.

use crate::error::{Error, Result};

/// Parses `1.2.3`, `v1.2.3`, `1.2.3-beta.1+build` and drops the pre-release and
/// build fields (ADR 0017): `1.2.3-beta` is the same release as `1.2.3`.
pub fn core(version: &str) -> Result<(u64, u64, u64)> {
    let trimmed = version.trim().trim_start_matches('v');
    let parsed = semver::Version::parse(trimmed)
        .map_err(|e| Error::Manifest(format!("version '{version}': {e}")))?;
    Ok((parsed.major, parsed.minor, parsed.patch))
}

/// True when `candidate` is strictly newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> Result<bool> {
    Ok(core(candidate)? > core(current)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_older_equal() {
        assert!(is_newer("0.2.0", "0.1.9").unwrap());
        assert!(is_newer("1.0.0", "0.99.99").unwrap());
        assert!(!is_newer("0.1.0", "0.1.0").unwrap());
        assert!(!is_newer("0.1.0", "0.2.0").unwrap());
    }

    #[test]
    fn numeric_not_lexicographic() {
        assert!(is_newer("0.10.0", "0.9.0").unwrap());
    }

    #[test]
    fn pre_release_and_build_are_ignored() {
        assert!(!is_newer("0.2.0-beta.1", "0.2.0").unwrap());
        assert!(!is_newer("0.2.0", "0.2.0-rc.1+abc").unwrap());
        assert!(is_newer("v0.3.0-beta", "0.2.0").unwrap());
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(is_newer("latest", "0.1.0").is_err());
    }
}
