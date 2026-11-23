//! The knowledge graph view (docs/integrations/16-knowledge-graph-plan.md, features 1 to 3).
//! Pure parts (`geometry`, `data`, `scene`, `style`) are unit tested without
//! GPUI; `paint` draws a scene; the page and the panels are in
//! `workspace/graph_page.rs`.

pub mod data;
pub mod geometry;
pub mod paint;
pub mod scene;
pub mod style;
