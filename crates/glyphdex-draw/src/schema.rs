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

/// Marker key in `Element::extra` listing fields that were an explicit JSON
/// `null` in the source and have no typed `Option` slot to keep that. Excalidraw
/// writes `"frameId": null` and `"roundness": null` and the difference to an
/// absent key is meaningful (`roundness: null` is sharp, absent is the default).
/// [`parse`] adds it, [`to_json`] consumes it. Serializing a [`Drawing`]
/// directly with serde leaves it in place.
pub const NULL_KEYS: &str = "__glyphdexNullKeys";

/// Parse a `.excalidraw` JSON document.
pub fn parse(json: &str) -> Result<Drawing, serde_json::Error> {
    let raw: Value = serde_json::from_str(json)?;
    let mut d: Drawing = serde_json::from_value(raw.clone())?;
    let raws = raw.get("elements").and_then(Value::as_array);
    for (e, r) in d.elements.iter_mut().zip(raws.into_iter().flatten()) {
        let Some(obj) = r.as_object() else { continue };
        let nulls: Vec<Value> = obj
            .iter()
            .filter(|(k, v)| v.is_null() && !e.extra.contains_key(*k))
            .map(|(k, _)| Value::String(k.clone()))
            .collect();
        if !nulls.is_empty() {
            e.extra.insert(NULL_KEYS.into(), Value::Array(nulls));
        }
    }
    Ok(d)
}

/// Serialize back to JSON, restoring explicit nulls recorded by [`parse`].
pub fn to_json(d: &Drawing) -> Result<String, serde_json::Error> {
    serde_json::to_string(&to_value(d)?)
}

/// Like [`to_json`], as a JSON value.
pub fn to_value(d: &Drawing) -> Result<Value, serde_json::Error> {
    let mut v = serde_json::to_value(d)?;
    if let Some(els) = v.get_mut("elements").and_then(Value::as_array_mut) {
        for e in els {
            let Some(obj) = e.as_object_mut() else {
                continue;
            };
            if let Some(Value::Array(keys)) = obj.remove(NULL_KEYS) {
                for k in keys.iter().filter_map(Value::as_str) {
                    obj.entry(k.to_string()).or_insert(Value::Null);
                }
            }
        }
    }
    Ok(v)
}

/// Structural JSON equality where numbers compare by value (`8` equals `8.0`).
pub fn json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_equal(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_equal(v, w)))
        }
        _ => a == b,
    }
}

/// First difference between two JSON values as a path plus both sides, or `None`.
pub fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => {
                        if let Some(d) = first_diff(v, w, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{k}: present before, missing after")),
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}.{k}: missing before, present after"))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: length {} vs {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (p, q))| first_diff(p, q, &format!("{path}[{i}]")))
        }
        _ => (!json_equal(a, b)).then(|| format!("{path}: {a} vs {b}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_nulls_survive_and_absent_keys_stay_absent() {
        let src = r#"{"elements":[{"id":"a","type":"text","containerId":null,"frameId":null,
            "roundness":null,"boundElements":null},{"id":"b","type":"text"}]}"#;
        let out = to_value(&parse(src).unwrap()).unwrap();
        let (a, b) = (&out["elements"][0], &out["elements"][1]);
        for k in ["containerId", "frameId", "roundness", "boundElements"] {
            assert!(a.get(k).is_some_and(Value::is_null), "{k}");
            assert!(b.get(k).is_none(), "{k}");
        }
        assert!(a.get(NULL_KEYS).is_none());
    }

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
