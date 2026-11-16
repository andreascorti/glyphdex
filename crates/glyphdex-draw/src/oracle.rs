//! Fidelity oracle: the arrow coordinates stored in real Excalidraw files are
//! Excalidraw's own output of the binding algorithm, so recomputing every bound
//! end from its binding on the unmodified scene must reproduce them.
//!
//! Each end is checked independently: the adjacent arrow point is taken as
//! stored, then the end is recomputed with [`crate::binding::bound_edge_point`].

use std::collections::BTreeMap;

use crate::binding::{bound_edge_point, distance_to_shape, global_points};
use crate::scene::Scene;

#[derive(Debug, Clone)]
pub struct EndResult {
    pub arrow_id: String,
    pub start: bool,
    /// Euclidean distance between recomputed and stored end point.
    pub err: f64,
    /// Descriptive features of the case, used to categorize failures.
    pub tags: Vec<String>,
}

/// Check every bound end of every live non-elbow arrow in the scene.
pub fn check_scene(scene: &Scene) -> Vec<EndResult> {
    let mut out = Vec::new();
    for a in scene.live().filter(|e| e.is_arrow() && !e.is_elbow()) {
        let pts = global_points(a);
        if pts.len() < 2 {
            continue;
        }
        for start in [true, false] {
            let Some(b) = (if start {
                &a.start_binding
            } else {
                &a.end_binding
            }) else {
                continue;
            };
            let Some(shape) = scene.get(&b.element_id) else {
                continue;
            };
            let (edge, adj) = if start {
                (0, 1)
            } else {
                (pts.len() - 1, pts.len() - 2)
            };
            let got = bound_edge_point(shape, b, pts[adj]);
            let err = (got[0] - pts[edge][0]).hypot(got[1] - pts[edge][1]);
            let mut tags = vec![
                format!("shape:{}", shape.kind),
                if pts.len() == 2 {
                    "arrow:2pt".into()
                } else {
                    "arrow:multipt".into()
                },
            ];
            let grouped = |g: &Option<Vec<String>>| g.as_ref().is_some_and(|g| !g.is_empty());
            if a.angle != 0.0 {
                tags.push("arrow:rotated".into());
            }
            if grouped(&a.group_ids) {
                tags.push("arrow:grouped".into());
            }
            if shape.angle != 0.0 {
                tags.push("shape:rotated".into());
            }
            if grouped(&shape.group_ids) {
                tags.push("shape:grouped".into());
            }
            if shape.frame_id.is_some() {
                tags.push("shape:framed".into());
            }
            if b.focus.abs() > 1.0 {
                tags.push("focus:abs>1".into());
            }
            if b.gap <= 1.0 {
                tags.push("gap:<=1".into());
            }
            // Where is the STORED end relative to the shape it claims to be bound to?
            let sd = distance_to_shape(shape, pts[edge]);
            tags.push(if sd < -1.0 {
                "stored:inside-shape".into()
            } else if (sd - b.gap).abs() <= 1.0 {
                "stored:at-gap".into()
            } else {
                "stored:off-gap".into()
            });
            let same = a.start_binding.as_ref().zip(a.end_binding.as_ref());
            if same.is_some_and(|(s, e)| s.element_id == e.element_id) {
                tags.push("arrow:both-ends-same-shape".into());
            }
            // Excalidraw ids are 21-char nanoids (or 8 chars in old files); anything else
            // was written by a script, so its points never came from Excalidraw.
            if a.id.len() != 21 && a.id.len() != 8 {
                tags.push("arrow:script-id".into());
            }
            if a.has_roundness() && pts.len() > 2 {
                tags.push("arrow:curved".into());
            }
            out.push(EndResult {
                arrow_id: a.id.clone(),
                start,
                err,
                tags,
            });
        }
    }
    out
}

/// Single most likely cause of a failed end, in priority order.
pub fn primary_cause(r: &EndResult) -> &'static str {
    let has = |t: &str| r.tags.iter().any(|x| x == t);
    if has("arrow:script-id") {
        "script-generated arrow (not Excalidraw output)"
    } else if has("arrow:rotated") {
        "rotated arrow (not ported)"
    } else if has("stored:inside-shape") {
        "stored end inside the shape (dropped inside, never re-snapped)"
    } else if has("stored:off-gap") {
        "stored end not at its gap (stale after shape resize or edit)"
    } else if r.err <= 3.0 {
        "at gap, small drift (1 to 3 px)"
    } else {
        "at gap, large mismatch (focus or adjacent point stale)"
    }
}

/// Aggregated oracle outcome.
#[derive(Debug, Default)]
pub struct Report {
    pub tolerance: f64,
    pub total: usize,
    pub passed: usize,
    /// tag -> (cases, passed)
    pub by_tag: BTreeMap<String, (usize, usize)>,
    /// tag -> failures having it
    pub fail_tags: BTreeMap<String, usize>,
    pub failures: Vec<(String, EndResult)>,
    /// primary cause -> failures
    pub by_cause: BTreeMap<&'static str, usize>,
    /// Ends that are comparable with Excalidraw's algorithm: Excalidraw-written,
    /// not rotated, stored end not left inside the shape.
    pub comparable: usize,
    pub comparable_passed: usize,
}

impl Report {
    pub fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            ..Default::default()
        }
    }

    pub fn add(&mut self, drawing: &str, results: Vec<EndResult>) {
        for r in results {
            self.total += 1;
            let ok = r.err <= self.tolerance;
            if ok {
                self.passed += 1;
            }
            let skip = ["arrow:script-id", "arrow:rotated", "stored:inside-shape"];
            if !r.tags.iter().any(|t| skip.contains(&t.as_str())) {
                self.comparable += 1;
                self.comparable_passed += usize::from(ok);
            }
            for t in &r.tags {
                let e = self.by_tag.entry(t.clone()).or_default();
                e.0 += 1;
                if ok {
                    e.1 += 1;
                } else {
                    *self.fail_tags.entry(t.clone()).or_default() += 1;
                }
            }
            if !ok {
                *self.by_cause.entry(primary_cause(&r)).or_default() += 1;
                self.failures.push((drawing.to_string(), r));
            }
        }
    }

    pub fn summary(&self) -> String {
        let mut o = format!(
            "tolerance {} px: {}/{} ends pass ({:.2}%), {} fail\n\nby tag (cases, pass, pass%):\n",
            self.tolerance,
            self.passed,
            self.total,
            100.0 * self.passed as f64 / self.total.max(1) as f64,
            self.failures.len()
        );
        o.insert_str(
            0,
            &format!(
                "comparable subset (no script ids, rotation, or inside-shape ends): {}/{} ({:.2}%)\n",
                self.comparable_passed,
                self.comparable,
                100.0 * self.comparable_passed as f64 / self.comparable.max(1) as f64
            ),
        );
        for (t, (n, p)) in &self.by_tag {
            o += &format!(
                "  {t:<16} {n:>5} {p:>5} {:>6.1}%\n",
                100.0 * *p as f64 / *n as f64
            );
        }
        o += "\nfailures per tag:\n";
        for (t, n) in &self.fail_tags {
            o += &format!("  {t:<16} {n}\n");
        }
        o += "\nfailures by primary cause:\n";
        for (c, n) in &self.by_cause {
            o += &format!("  {n:>4}  {c}\n");
        }
        let mut errs: Vec<f64> = self.failures.iter().map(|(_, r)| r.err).collect();
        errs.sort_by(|a, b| a.total_cmp(b));
        if !errs.is_empty() {
            o += &format!(
                "\nfailure error px: min {:.2} median {:.2} max {:.2}\n",
                errs[0],
                errs[errs.len() / 2],
                errs[errs.len() - 1]
            );
        }
        o
    }
}
