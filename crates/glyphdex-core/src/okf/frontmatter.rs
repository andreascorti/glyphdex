//! OKF frontmatter model with a stable YAML key order and lossless handling
//! of unknown keys.

use serde_yaml_ng::{Mapping, Value};

/// An actor and an instant: `generated` and each `verified` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    /// `<producer>/<version>`, `human:<id>` or `process:<id>`.
    pub by: String,
    /// ISO 8601 instant with offset.
    pub at: Option<String>,
}

impl Stamp {
    fn from_value(v: &Value) -> Option<Stamp> {
        let m = v.as_mapping()?;
        let by = scalar(m.get("by")?)?;
        let at = m.get("at").and_then(scalar);
        Some(Stamp { by, at })
    }

    fn to_value(&self) -> Value {
        let mut m = Mapping::new();
        m.insert("by".into(), Value::String(self.by.clone()));
        if let Some(at) = &self.at {
            m.insert("at".into(), Value::String(at.clone()));
        }
        Value::Mapping(m)
    }
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// OKF frontmatter. Serialisation order: type, title, description, resource,
/// tags, generated, verified, status, stale_after, sources, then unknown keys
/// in their original order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OkfFrontmatter {
    pub type_: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub resource: Option<String>,
    pub tags: Vec<String>,
    pub generated: Option<Stamp>,
    pub verified: Vec<Stamp>,
    pub status: Option<String>,
    pub stale_after: Option<String>,
    pub sources: Vec<Value>,
    /// Unknown keys, preserved in order.
    pub extra: Vec<(String, Value)>,
}

impl OkfFrontmatter {
    /// Parses a YAML mapping. `None` when the text is not a mapping.
    /// `canvases` (Glyphdex drawing data) is dropped. A known key whose value
    /// has an unexpected shape is kept verbatim among the unknown keys.
    pub fn from_yaml(yaml: &str) -> Option<OkfFrontmatter> {
        match serde_yaml_ng::from_str::<Value>(yaml).ok()? {
            Value::Mapping(m) => Some(Self::from_mapping(&m)),
            Value::Null => Some(OkfFrontmatter::default()),
            _ => None,
        }
    }

    pub fn from_mapping(map: &Mapping) -> OkfFrontmatter {
        let mut fm = OkfFrontmatter::default();
        for (k, v) in map {
            let Some(key) = k.as_str() else { continue };
            let ok = match key {
                "type" => scalar(v).map(|s| fm.type_ = s).is_some(),
                "title" => scalar(v).map(|s| fm.title = Some(s)).is_some(),
                "description" => scalar(v).map(|s| fm.description = Some(s)).is_some(),
                "resource" => scalar(v).map(|s| fm.resource = Some(s)).is_some(),
                "status" => scalar(v).map(|s| fm.status = Some(s)).is_some(),
                "stale_after" => scalar(v).map(|s| fm.stale_after = Some(s)).is_some(),
                "tags" => {
                    // Own tag parsing lives in note.rs; this is for round trips.
                    match v {
                        Value::Sequence(s) => {
                            fm.tags = s.iter().filter_map(scalar).collect();
                            true
                        }
                        Value::String(s) => {
                            fm.tags = s
                                .split([',', ' '])
                                .filter(|t| !t.is_empty())
                                .map(str::to_string)
                                .collect();
                            true
                        }
                        _ => false,
                    }
                }
                "generated" => Stamp::from_value(v)
                    .map(|s| fm.generated = Some(s))
                    .is_some(),
                "verified" => {
                    // A bare mapping is a one element list (OKF 5.2).
                    let items: Vec<&Value> = match v {
                        Value::Sequence(s) => s.iter().collect(),
                        other => vec![other],
                    };
                    let stamps: Vec<Stamp> =
                        items.iter().filter_map(|i| Stamp::from_value(i)).collect();
                    let all = stamps.len() == items.len();
                    if all {
                        fm.verified = stamps;
                    }
                    all
                }
                "sources" => match v {
                    Value::Sequence(s) => {
                        fm.sources = s.clone();
                        true
                    }
                    _ => false,
                },
                "canvases" => true,
                _ => false,
            };
            if !ok && key != "canvases" {
                fm.extra.push((key.to_string(), v.clone()));
            }
        }
        fm
    }

    /// The YAML mapping in the stable key order. Empty optional keys are omitted.
    pub fn to_mapping(&self) -> Mapping {
        let mut m = Mapping::new();
        let s = |v: &str| Value::String(v.to_string());
        m.insert("type".into(), s(&self.type_));
        for (k, v) in [
            ("title", &self.title),
            ("description", &self.description),
            ("resource", &self.resource),
        ] {
            if let Some(v) = v {
                m.insert(k.into(), s(v));
            }
        }
        if !self.tags.is_empty() {
            m.insert(
                "tags".into(),
                Value::Sequence(self.tags.iter().map(|t| s(t)).collect()),
            );
        }
        if let Some(g) = &self.generated {
            m.insert("generated".into(), g.to_value());
        }
        if !self.verified.is_empty() {
            m.insert(
                "verified".into(),
                Value::Sequence(self.verified.iter().map(Stamp::to_value).collect()),
            );
        }
        if let Some(v) = &self.status {
            m.insert("status".into(), s(v));
        }
        if let Some(v) = &self.stale_after {
            m.insert("stale_after".into(), s(v));
        }
        if !self.sources.is_empty() {
            m.insert("sources".into(), Value::Sequence(self.sources.clone()));
        }
        for (k, v) in &self.extra {
            if !m.contains_key(k.as_str()) {
                m.insert(Value::String(k.clone()), v.clone());
            }
        }
        m
    }

    /// YAML text without delimiters, ending in a newline.
    pub fn to_yaml(&self) -> String {
        serde_yaml_ng::to_string(&Value::Mapping(self.to_mapping())).unwrap_or_default()
    }

    /// The frontmatter block with `---` delimiters.
    pub fn to_block(&self) -> String {
        format!("---\n{}---\n", self.to_yaml())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn bare_verified_mapping_is_a_one_element_list() {
        let fm = OkfFrontmatter::from_yaml(
            "type: Note\nverified: { by: human:ana, at: 2026-06-25T09:00:00Z }\n",
        )
        .unwrap();
        assert_eq!(
            fm.verified,
            vec![Stamp {
                by: "human:ana".into(),
                at: Some("2026-06-25T09:00:00Z".into())
            }]
        );
        assert!(fm.extra.is_empty());
    }

    #[test]
    fn stable_key_order_and_unknown_keys_round_trip() {
        let src = "zeta: 1\nsources:\n- id: s1\n  resource: /a.md\nstatus: draft\ntype: Note\nalpha:\n  x: [1, 2]\ncanvases:\n  c1: {a: 1}\ntags: [a, b]\n";
        let fm = OkfFrontmatter::from_yaml(src).unwrap();
        let out = fm.to_yaml();
        let keys: Vec<&str> = out
            .lines()
            .filter(|l| !l.starts_with([' ', '-']))
            .map(|l| l.split(':').next().unwrap())
            .collect();
        assert_eq!(keys, ["type", "tags", "status", "sources", "zeta", "alpha"]);
        assert!(!out.contains("canvases"));
        let again = OkfFrontmatter::from_yaml(&out).unwrap();
        assert_eq!(again, fm);
        assert_eq!(
            fm.extra.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["zeta", "alpha"]
        );
    }

    #[test]
    fn odd_shapes_are_kept_as_unknown_keys() {
        let fm = OkfFrontmatter::from_yaml("type: Note\nverified: true\ngenerated: yes-please\n")
            .unwrap();
        assert!(fm.verified.is_empty() && fm.generated.is_none());
        assert_eq!(fm.extra.len(), 2);
        assert!(fm.to_yaml().contains("verified: true"));
    }

    #[test]
    fn non_mapping_yaml_is_rejected() {
        assert!(OkfFrontmatter::from_yaml("- a\n- b\n").is_none());
        assert!(OkfFrontmatter::from_yaml("key: [unclosed\n").is_none());
    }
}
