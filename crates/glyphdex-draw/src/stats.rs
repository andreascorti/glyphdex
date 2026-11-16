//! Arrow measurements over a set of drawings (decides the MVP scope).

use std::collections::BTreeMap;

use crate::scene::Scene;

#[derive(Debug, Default, Clone)]
pub struct ArrowStats {
    pub drawings: usize,
    pub arrows: usize,
    pub bound_both: usize,
    pub bound_one: usize,
    pub bound_none: usize,
    pub elbowed: usize,
    /// Non-elbow, more than 2 points, roundness set (smooth curve through points).
    pub curved: usize,
    /// Non-elbow, exactly 2 points (a straight segment even if `roundness` is set).
    pub straight_2pt: usize,
    /// Non-elbow, more than 2 points, sharp joints (polyline).
    pub multi_point_sharp: usize,
    /// Arrows with `isDeleted` (excluded from every other count).
    pub deleted: usize,
    /// 2-point arrows that carry `roundness` (still straight).
    pub two_pt_with_roundness: usize,
    /// Histogram of point counts (non-elbow arrows).
    pub point_counts: BTreeMap<usize, usize>,
    /// `[start+end bound, ...]` by 2pt-straight arrows only.
    pub straight_bound_both: usize,
    pub straight_bound_one: usize,
    pub rotated: usize,
    pub in_group: usize,
    pub in_frame: usize,
    /// Number of bound ends by target shape type.
    pub target_types: BTreeMap<String, usize>,
    /// Missing or deleted binding targets.
    pub dangling: usize,
    pub gaps: Vec<f64>,
    pub focuses: Vec<f64>,
}

impl ArrowStats {
    pub fn add(&mut self, scene: &Scene) {
        self.drawings += 1;
        self.deleted += scene
            .drawing
            .elements
            .iter()
            .filter(|e| e.is_arrow() && e.is_deleted)
            .count();
        for a in scene.live().filter(|e| e.is_arrow()) {
            self.arrows += 1;
            let n = a.points.as_ref().map_or(0, Vec::len);
            let ends = [&a.start_binding, &a.end_binding];
            match ends.iter().filter(|b| b.is_some()).count() {
                2 => self.bound_both += 1,
                1 => self.bound_one += 1,
                _ => self.bound_none += 1,
            }
            if a.is_elbow() {
                self.elbowed += 1;
            } else {
                *self.point_counts.entry(n).or_default() += 1;
                if n == 2 {
                    self.straight_2pt += 1;
                    if a.has_roundness() {
                        self.two_pt_with_roundness += 1;
                    }
                    match ends.iter().filter(|b| b.is_some()).count() {
                        2 => self.straight_bound_both += 1,
                        1 => self.straight_bound_one += 1,
                        _ => {}
                    }
                } else if a.has_roundness() {
                    self.curved += 1;
                } else {
                    self.multi_point_sharp += 1;
                }
            }
            if a.angle != 0.0 {
                self.rotated += 1;
            }
            if a.group_ids.as_ref().is_some_and(|g| !g.is_empty()) {
                self.in_group += 1;
            }
            if a.frame_id.is_some() {
                self.in_frame += 1;
            }
            for b in ends.into_iter().flatten() {
                self.gaps.push(b.gap);
                self.focuses.push(b.focus);
                match scene.get(&b.element_id) {
                    Some(t) if !t.is_deleted => {
                        *self.target_types.entry(t.kind.clone()).or_default() += 1
                    }
                    _ => self.dangling += 1,
                }
            }
        }
    }
}

impl ArrowStats {
    /// Human-readable summary (no per-binding dump).
    pub fn report(&self) -> String {
        let mut o = format!(
            "drawings {}  arrows(live) {}  deleted {}\nbound both {} / one {} / none {}\n\
             elbowed {}  straight 2pt {} (of which with roundness {}; bound both {}, one {})\n\
             curved (>2 pts, roundness) {}  polyline (>2 pts, sharp) {}\n\
             rotated {}  grouped {}  framed {}  dangling ends {}\npoint counts {:?}\ntargets {:?}\n",
            self.drawings,
            self.arrows,
            self.deleted,
            self.bound_both,
            self.bound_one,
            self.bound_none,
            self.elbowed,
            self.straight_2pt,
            self.two_pt_with_roundness,
            self.straight_bound_both,
            self.straight_bound_one,
            self.curved,
            self.multi_point_sharp,
            self.rotated,
            self.in_group,
            self.in_frame,
            self.dangling,
            self.point_counts,
            self.target_types
        );
        for p in [0.0, 10.0, 50.0, 90.0, 100.0] {
            o += &format!(
                "p{p:>3}: gap {:.2}  focus {:.3}\n",
                percentile(&self.gaps, p),
                percentile(&self.focuses, p)
            );
        }
        o
    }
}

/// Percentile (0..=100) of a slice, nearest rank.
pub fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let i = ((p / 100.0) * (s.len() - 1) as f64).round() as usize;
    s[i]
}
