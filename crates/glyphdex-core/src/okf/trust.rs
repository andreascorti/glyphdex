//! Trust tier and staleness, derived only from the fields OKF 5.3 to 5.5 specify.

use chrono::{DateTime, FixedOffset};

use super::frontmatter::OkfFrontmatter;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TrustTier {
    Unverified,
    MachineConfirmed,
    HumanReviewed,
}

/// No `verified` is unverified; any `human:` verifier is human reviewed;
/// otherwise machine confirmed.
pub fn trust_tier(fm: &OkfFrontmatter) -> TrustTier {
    if fm.verified.is_empty() {
        TrustTier::Unverified
    } else if fm.verified.iter().any(|s| s.by.starts_with("human:")) {
        TrustTier::HumanReviewed
    } else {
        TrustTier::MachineConfirmed
    }
}

/// `status`, defaulting to `stable` when absent.
pub fn effective_status(fm: &OkfFrontmatter) -> &str {
    fm.status
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("stable")
}

/// Stale when `now >= stale_after`. An absent or unparseable instant is not stale.
pub fn is_stale(fm: &OkfFrontmatter, now: DateTime<FixedOffset>) -> bool {
    fm.stale_after
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|t| now >= t)
}

#[cfg(test)]
mod tests {
    use super::super::frontmatter::Stamp;
    use super::*;
    use std::prelude::v1::test;

    fn with(by: &[&str]) -> OkfFrontmatter {
        OkfFrontmatter {
            verified: by
                .iter()
                .map(|b| Stamp {
                    by: (*b).into(),
                    at: None,
                })
                .collect(),
            ..OkfFrontmatter::default()
        }
    }

    #[test]
    fn tiers() {
        assert_eq!(trust_tier(&with(&[])), TrustTier::Unverified);
        assert_eq!(
            trust_tier(&with(&["process:nightly", "a/1"])),
            TrustTier::MachineConfirmed
        );
        assert_eq!(
            trust_tier(&with(&["a/1", "human:ana"])),
            TrustTier::HumanReviewed
        );
    }

    #[test]
    fn status_defaults_to_stable_and_staleness_is_a_comparison() {
        let mut fm = OkfFrontmatter::default();
        assert_eq!(effective_status(&fm), "stable");
        fm.status = Some("draft".into());
        assert_eq!(effective_status(&fm), "draft");
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap();
        assert!(!is_stale(&fm, at("2030-01-01T00:00:00Z")), "no stale_after");
        fm.stale_after = Some("2026-09-23T00:00:00Z".into());
        assert!(!is_stale(&fm, at("2026-09-22T23:59:59Z")));
        assert!(is_stale(&fm, at("2026-09-23T00:00:00Z")), "on the instant");
        assert!(
            is_stale(&fm, at("2026-09-23T02:00:00+02:00")),
            "offset aware"
        );
        fm.stale_after = Some("garbage".into());
        assert!(!is_stale(&fm, at("2030-01-01T00:00:00Z")));
    }
}
