//! In-app updates for Glyphdex (ADR 0015): find a newer release, download it,
//! prove it is genuine, unpack it, and (see `install`) swap it in.
//!
//! This crate has no UI. The app drives it from a background thread and shows
//! the state; the pure steps here are unit tested without a network.

pub mod check;
pub mod download;
pub mod error;
pub mod fetch;
pub mod flow;
pub mod install;
pub mod manifest;
pub mod release;
pub mod sign;
pub mod stage;
pub mod state;
pub mod version;

pub use check::{CheckOutcome, CheckParams, Release, check};
pub use ed25519_dalek::VerifyingKey;
pub use error::{Error, FailureKind, Result};
pub use fetch::{CurlFetcher, Fetcher};

/// Where the manifest lives. The signature is next to it with `.sig` appended.
/// One constant, so a separate release repo later is a one line change.
pub const MANIFEST_URL: &str =
    "https://github.com/andreascorti/glyphdex/releases/latest/download/latest.json";

/// The project page, shown in the About dialog.
pub const REPO_PAGE: &str = "https://github.com/andreascorti/glyphdex";

/// The page the user is sent to when an update cannot be installed in place.
pub const RELEASES_PAGE: &str = "https://github.com/andreascorti/glyphdex/releases/latest";

/// The public half of the update signing key (base64). See docs/20-updates.md
/// for how it is generated and rotated.
pub const EMBEDDED_PUBLIC_KEY: &str = "fAKCAlt5Qu6BnJeP0SOfoIqwzGKujN6n2ttkFc2+ysc=";
