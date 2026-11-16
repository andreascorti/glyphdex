//! Element style: the [`StylePatch`] a UI applies to a selection, and the
//! shared-value read-back that lets it highlight the current choices.
//!
//! Follows Excalidraw v0.17.6 `actions/actionProperties.tsx`: stroke colour and
//! opacity also reach the bound label of a container (`changeProperty(...,
//! true)`), background, fill, stroke width and style, and roundness do not;
//! roundness is `{"type":3}` for rectangles (`isUsingAdaptiveRadius`) and
//! `{"type":2}` for diamonds, lines and arrows, `null` when sharp.

use serde_json::json;

use crate::edit::command::{EditError, set_text};
use crate::edit::new::TextMeasure;
use crate::label::label_id;
use crate::scene::Scene;
use crate::schema::Element;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillStyle {
    Hachure,
    CrossHatch,
    Solid,
    Zigzag,
}

impl FillStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hachure => "hachure",
            Self::CrossHatch => "cross-hatch",
            Self::Solid => "solid",
            Self::Zigzag => "zigzag",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Hachure, Self::CrossHatch, Self::Solid, Self::Zigzag]
            .into_iter()
            .find(|v| v.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeStyle {
    Solid,
    Dashed,
    Dotted,
}

impl StrokeStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Solid, Self::Dashed, Self::Dotted]
            .into_iter()
            .find(|v| v.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Roundness {
    Sharp,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Left, Self::Center, Self::Right]
            .into_iter()
            .find(|v| v.as_str() == s)
    }
}

/// A partial style: only the `Some` fields change anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StylePatch {
    pub stroke_color: Option<String>,
    pub background_color: Option<String>,
    pub fill_style: Option<FillStyle>,
    pub stroke_width: Option<f64>,
    pub stroke_style: Option<StrokeStyle>,
    /// 0 to 100.
    pub opacity: Option<f64>,
    pub roundness: Option<Roundness>,
    pub font_size: Option<f64>,
    pub text_align: Option<TextAlign>,
}

impl StylePatch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn validate(&self) -> Result<(), EditError> {
        let bad = |v: Option<f64>, min_exclusive: f64| {
            v.is_some_and(|v| !v.is_finite() || v <= min_exclusive)
        };
        if bad(self.stroke_width, 0.0) || bad(self.font_size, 0.0) {
            return Err(EditError::Invalid(
                "stroke width and font size must be positive".into(),
            ));
        }
        if self.opacity.is_some_and(|o| !o.is_finite()) {
            return Err(EditError::Invalid("opacity must be a number".into()));
        }
        Ok(())
    }
}

fn has_background(e: &Element) -> bool {
    !matches!(e.kind.as_str(), "text" | "arrow")
}

/// Excalidraw roundness type for `e`, `None` when it has no roundness.
fn roundness_type(e: &Element) -> Option<u8> {
    match e.kind.as_str() {
        "rectangle" => Some(3),
        "diamond" | "line" => Some(2),
        "arrow" if !e.is_elbow() => Some(2),
        _ => None,
    }
}

/// Apply the shape properties of `p` to one element (no label handling, no
/// re-measuring). Text only takes stroke colour and opacity.
pub(crate) fn patch_element(e: &mut Element, p: &StylePatch) {
    if let Some(c) = &p.stroke_color {
        e.stroke_color = Some(c.clone());
    }
    if let Some(o) = p.opacity {
        e.opacity = Some(o.clamp(0.0, 100.0));
    }
    if e.kind != "text" {
        if let Some(w) = p.stroke_width {
            e.stroke_width = Some(w);
        }
        if let Some(s) = p.stroke_style {
            e.stroke_style = Some(s.as_str().into());
        }
    }
    if has_background(e) {
        if let Some(c) = &p.background_color {
            e.background_color = Some(c.clone());
        }
        if let Some(f) = p.fill_style {
            e.fill_style = Some(f.as_str().into());
        }
    }
    if let (Some(r), Some(t)) = (p.roundness, roundness_type(e)) {
        e.roundness = Some(match r {
            Roundness::Round => json!({ "type": t }),
            Roundness::Sharp => json!(null),
        });
    }
}

/// Style a not yet created element: shape properties plus text font size and
/// alignment, re-measuring text with `measure`.
pub(crate) fn patch_new_element(e: &mut Element, p: &StylePatch, measure: TextMeasure) {
    patch_element(e, p);
    if e.kind != "text" {
        return;
    }
    if let Some(a) = p.text_align {
        e.text_align = Some(a.as_str().into());
    }
    if let Some(fs) = p.font_size {
        e.font_size = Some(fs);
        let (w, h) = measure(e.text.as_deref().unwrap_or(""), fs);
        (e.width, e.height) = (w, h);
    }
}

fn patch_text(scene: &mut Scene, id: &str, p: &StylePatch, measure: TextMeasure) {
    let Some(t) = scene.get_mut(id) else { return };
    if let Some(a) = p.text_align {
        t.text_align = Some(a.as_str().into());
    }
    let Some(fs) = p.font_size else { return };
    t.font_size = Some(fs);
    let text = t.text.clone().filter(|s| !s.is_empty());
    let original = t.extra.get("originalText").cloned();
    if let Some(text) = text {
        // Re-measures, keeps the anchor implied by the alignment, and grows
        // the container when the label no longer fits.
        set_text(scene, id, &text, measure);
        if let (Some(o), Some(t)) = (original, scene.get_mut(id)) {
            t.extra.insert("originalText".into(), o);
        }
    }
}

/// Apply `p` to `ids`. Container labels follow stroke colour and opacity, and
/// take font size and alignment.
pub(super) fn set_style(
    scene: &mut Scene,
    ids: &[String],
    p: &StylePatch,
    measure: TextMeasure,
) -> Result<(), EditError> {
    p.validate()?;
    if let Some(i) = ids.iter().find(|i| scene.get(i).is_none()) {
        return Err(EditError::NotFound(i.clone()));
    }
    let mut texts: Vec<String> = Vec::new();
    for id in ids {
        let Some(e) = scene.get_mut(id) else { continue };
        patch_element(e, p);
        let target = if e.kind == "text" {
            Some(id.clone())
        } else {
            label_id(scene, id)
        };
        if let Some(t) = target
            && !texts.contains(&t)
        {
            if &t != id
                && let Some(l) = scene.get_mut(&t)
            {
                patch_element(l, p);
            }
            texts.push(t);
        }
    }
    for t in &texts {
        patch_text(scene, t, p, measure);
    }
    Ok(())
}

/// `Some(v)` when every item is `Some(v)` with the same `v`; `None` when mixed,
/// empty, or when any item has no value.
fn shared<T: PartialEq>(mut it: impl Iterator<Item = Option<T>>) -> Option<T> {
    let first = it.next()??;
    it.all(|x| x.as_ref() == Some(&first)).then_some(first)
}

/// The style value shared by every element in `ids` that the property applies
/// to; a field is `None` when they differ or none applies.
pub(super) fn selection_style(scene: &Scene, ids: &[String]) -> StylePatch {
    let els: Vec<&Element> = ids
        .iter()
        .filter_map(|i| scene.get(i))
        .filter(|e| !e.is_deleted)
        .collect();
    let texts: Vec<&Element> = els
        .iter()
        .filter_map(|e| {
            if e.kind == "text" {
                Some(*e)
            } else {
                label_id(scene, &e.id).and_then(|l| scene.get(&l))
            }
        })
        .collect();
    let of = |pred: fn(&Element) -> bool| els.iter().copied().filter(move |e| pred(e));
    StylePatch {
        stroke_color: shared(els.iter().map(|e| e.stroke_color.clone())),
        opacity: shared(els.iter().map(|e| e.opacity)),
        background_color: shared(of(has_background).map(|e| e.background_color.clone())),
        fill_style: shared(
            of(has_background).map(|e| e.fill_style.as_deref().and_then(FillStyle::parse)),
        ),
        stroke_width: shared(of(|e| e.kind != "text").map(|e| e.stroke_width)),
        stroke_style: shared(
            of(|e| e.kind != "text")
                .map(|e| e.stroke_style.as_deref().and_then(StrokeStyle::parse)),
        ),
        roundness: shared(of(|e| roundness_type(e).is_some()).map(|e| {
            Some(if e.has_roundness() {
                Roundness::Round
            } else {
                Roundness::Sharp
            })
        })),
        font_size: shared(texts.iter().map(|t| t.font_size)),
        text_align: shared(
            texts
                .iter()
                .map(|t| t.text_align.as_deref().and_then(TextAlign::parse)),
        ),
    }
}
