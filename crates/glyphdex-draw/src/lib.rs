//! glyphdex diagram engine (headless core).
//!
//! Modules: [`schema`] (Excalidraw JSON, lossless round trip), [`scene`]
//! (element lookup and mutation), [`binding`] (connector geometry),
//! [`svg`] (export), [`vault`] (loading `.excalidraw` and `.excalidraw.md`),
//! [`stats`] (arrow measurements) and [`oracle`] (fidelity check against
//! stored Excalidraw output). No GUI dependency.

pub mod binding;
pub mod edit;
pub mod font;
pub mod label;
pub mod layout;
pub mod oracle;
pub mod scene;
pub mod schema;
pub mod stats;
pub mod svg;
pub mod vault;
