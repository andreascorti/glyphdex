//! The knowledge graph of a dex (docs/integrations/16-knowledge-graph-plan.md). Pure
//! logic: no GPUI, no IO beyond the proposal store. Two owners work in
//! parallel here, so each module has one owner:
//!
//! - graph model and layout: `model`, `build`, `metrics`, `layout`, `lists`
//! - suggestions and proposals: `mentions`, `similar`, `proposals`, `accept`
//! - later streams add `insights` and extend the above.

pub mod accept;
pub mod build;
pub mod insights;
pub mod layout;
pub mod lists;
pub mod mentions;
pub mod metrics;
pub mod model;
pub mod proposals;
pub mod similar;
