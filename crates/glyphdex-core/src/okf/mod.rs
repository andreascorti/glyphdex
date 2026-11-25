//! OKF (Open Knowledge Format v0.2) support: a pure, on demand view of dex
//! notes as OKF concepts, link translation, the provenance sidecar, `index.md`
//! and `log.md` rendering, a conformance checker and trust helpers.
//! See `docs/17-okf-plan.md`. Nothing here ever rewrites a note.

pub mod check;
pub mod concept;
pub mod frontmatter;
pub mod index;
pub mod links;
pub mod review;
pub mod sidecar;
pub mod trust;

pub use check::{Violation, ViolationKind, check_bundle};
pub use concept::{OkfConcept, TypeRules, concept_for};
pub use frontmatter::{OkfFrontmatter, Stamp};
pub use index::{IndexEntry, LogEntry, render_index, render_log};
pub use links::{AssetRef, resolver_for, translate_body};
pub use sidecar::{Event, Sidecar};
pub use trust::{TrustTier, is_stale, trust_tier};

/// The OKF version this module implements.
pub const OKF_VERSION: &str = "0.2";
