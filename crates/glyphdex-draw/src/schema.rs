//! Excalidraw JSON schema (MVP element set), round-trip tolerant.
//!
//! Every struct carries a `#[serde(flatten)] extra` map so fields this crate
//! does not model survive a read/write cycle.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Unknown fields, preserved verbatim.
pub type Extra = Map<String, Value>;

/// A whole `.excalidraw` document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    #[serde(default)]
    pub elements: Vec<Element>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Arrow-to-shape binding (`startBinding` / `endBinding`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub element_id: String,
    #[serde(default)]
    pub focus: f64,
    #[serde(default)]
    pub gap: f64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Entry of `boundElements` (arrows and text attached to a shape).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoundElement {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// One drawing element. `kind` stays a string so unknown types round trip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub angle: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_binding: Option<Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_binding: Option<Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_elements: Option<Vec<BoundElement>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<String>,
    #[serde(default)]
    pub is_deleted: bool,
    /// `true` for elbow arrows (newer Excalidraw).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elbowed: Option<bool>,
    /// `null` means sharp; `{"type": n}` means rounded/curved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roundness: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_arrowhead: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_arrowhead: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Element {
    /// Shapes an arrow can bind to.
    pub fn is_bindable(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "rectangle" | "ellipse" | "diamond" | "image" | "text" | "embeddable" | "frame"
        )
    }

    pub fn is_arrow(&self) -> bool {
        self.kind == "arrow"
    }

    pub fn is_elbow(&self) -> bool {
        self.elbowed == Some(true)
    }

    /// Roundness set and not null (curved arrow, rounded rectangle).
    pub fn has_roundness(&self) -> bool {
        self.roundness.as_ref().is_some_and(|r| !r.is_null())
    }
}

/// Parse a `.excalidraw` JSON document.
pub fn parse(json: &str) -> Result<Drawing, serde_json::Error> {
    serde_json::from_str(json)
}

/// Serialize back to JSON.
pub fn to_json(d: &Drawing) -> Result<String, serde_json::Error> {
    serde_json::to_string(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_survive_round_trip() {
        let src = r##"{"type":"excalidraw","version":2,"elements":[
            {"id":"a","type":"arrow","x":1,"y":2,"width":3,"height":4,"angle":0,
             "points":[[0,0],[3,4]],"futureField":{"k":[1,2]},
             "startBinding":{"elementId":"b","focus":0.1,"gap":8,"fixedPoint":[0.5,1]}}],
            "appState":{"viewBackgroundColor":"#fff"}}"##;
        let d = parse(src).unwrap();
        let out: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
        let orig: Value = serde_json::from_str(src).unwrap();
        assert_eq!(out["appState"], orig["appState"]);
        let (o, a) = (&out["elements"][0], &orig["elements"][0]);
        assert_eq!(o["futureField"], a["futureField"]);
        // Integers come back as floats (8 -> 8.0): equal as JSON numbers.
        assert_eq!(
            o["startBinding"]["fixedPoint"],
            a["startBinding"]["fixedPoint"]
        );
        assert_eq!(o["startBinding"]["gap"].as_f64(), Some(8.0));
        assert_eq!(o["points"][1][1].as_f64(), Some(4.0));
    }
}
