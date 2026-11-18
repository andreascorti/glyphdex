//! Pure geometry of the graph view: the camera transform, hit testing,
//! culling, label level of detail and keyboard navigation. No GPUI, so it is
//! unit tested. The camera is the drawing canvas's own (`canvas_tool::Camera`):
//! a world point `(x, y)` at the top-left of the view and `zoom` view pixels
//! per world unit.

use crate::canvas_tool::Camera;

/// A point in view pixels (origin at the top-left of the graph area).
pub type P = [f64; 2];

/// The size of the graph area in view pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub w: f64,
    pub h: f64,
}

pub fn to_view(cam: Camera, world: (f32, f32)) -> P {
    cam.to_view([f64::from(world.0), f64::from(world.1)])
}

pub fn to_world(cam: Camera, view: P) -> (f32, f32) {
    let w = cam.to_scene(view);
    (w[0] as f32, w[1] as f32)
}

/// World radius of a node (ADR 0011: about 2.5 + 1.6 * sqrt(degree), capped).
/// `degree` is the link degree, which ignores folder and tag edges.
pub fn world_radius(degree: u32) -> f64 {
    (2.5 + 1.6 * f64::from(degree).sqrt()).min(16.0)
}

/// Radius on screen. Nodes shrink and grow less than the world does, so they
/// stay visible when zoomed out and do not become blobs when zoomed in.
pub fn screen_radius(degree: u32, zoom: f64) -> f64 {
    world_radius(degree) * zoom.sqrt().clamp(0.55, 2.2)
}

/// The pointer may be a little off a small node and still hit it.
pub fn hit_radius(screen_radius: f64) -> f64 {
    screen_radius.max(6.0)
}

/// The topmost visible node under `at` (view pixels): among the nodes whose
/// hit circle holds the point, the nearest centre; ties go to the later node,
/// which is drawn on top. `radius(i)` is the screen radius of node `i`.
pub fn hit_test(
    positions: &[(f32, f32)],
    visible: &[bool],
    radius: impl Fn(usize) -> f64,
    cam: Camera,
    at: P,
) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, &pos) in positions.iter().enumerate() {
        if !visible.get(i).copied().unwrap_or(false) {
            continue;
        }
        let c = to_view(cam, pos);
        let d = ((c[0] - at[0]).powi(2) + (c[1] - at[1]).powi(2)).sqrt();
        if d <= hit_radius(radius(i)) && best.is_none_or(|(_, bd)| d <= bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// Whether a node at view point `c` with radius `r` touches the viewport.
pub fn node_in_view(c: P, r: f64, vp: Viewport) -> bool {
    c[0] + r >= 0.0 && c[0] - r <= vp.w && c[1] + r >= 0.0 && c[1] - r <= vp.h
}

/// Whether the segment `a`-`b` may touch the viewport. Conservative: its
/// bounding box is tested, so a diagonal that passes a corner outside can be
/// kept, but a segment that is visible is never dropped.
pub fn segment_in_view(a: P, b: P, vp: Viewport) -> bool {
    a[0].max(b[0]) >= 0.0
        && a[0].min(b[0]) <= vp.w
        && a[1].max(b[1]) >= 0.0
        && a[1].min(b[1]) <= vp.h
}

/// How many of the most connected nodes get a label at this zoom: a few hubs
/// when zoomed out, more as the user zooms in, all of them close up.
pub fn label_budget(zoom: f64) -> usize {
    if zoom >= 2.0 {
        usize::MAX
    } else {
        // 6 at zoom 0.25, 24 at 0.5, about 100 at 1.0, then growing fast.
        (96.0 * zoom * zoom).round().max(4.0) as usize
    }
}

/// Whether node with degree `rank` (0 = most connected) gets a label.
/// `emphasised` is true for the hovered and the selected node, which always do.
pub fn label_visible(rank: usize, zoom: f64, emphasised: bool) -> bool {
    emphasised || rank < label_budget(zoom)
}

/// The most connected nodes first: `rank[i]` is the position of node `i` when
/// sorted by degree (descending) then index.
pub fn degree_ranks(degree: &[u32]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..degree.len()).collect();
    order.sort_by(|&a, &b| degree[b].cmp(&degree[a]).then(a.cmp(&b)));
    let mut rank = vec![0; degree.len()];
    for (r, i) in order.into_iter().enumerate() {
        rank[i] = r;
    }
    rank
}

/// A camera that shows all `positions` (those flagged visible) in a view of
/// `vp`, or the default camera when nothing is visible.
pub fn fit_camera(positions: &[(f32, f32)], visible: &[bool], vp: Viewport) -> Camera {
    let mut b: Option<[f64; 4]> = None;
    for (i, p) in positions.iter().enumerate() {
        if !visible.get(i).copied().unwrap_or(false) {
            continue;
        }
        let (x, y) = (f64::from(p.0), f64::from(p.1));
        let r = b.get_or_insert([x, y, x, y]);
        r[0] = r[0].min(x);
        r[1] = r[1].min(y);
        r[2] = r[2].max(x);
        r[3] = r[3].max(y);
    }
    match b {
        Some(b) if vp.w > 0.0 && vp.h > 0.0 => Camera::fit(b, vp.w, vp.h),
        _ => Camera::default(),
    }
}

/// A camera centred on `world` at the current zoom.
pub fn center_on(cam: Camera, world: (f32, f32), vp: Viewport) -> Camera {
    Camera {
        x: f64::from(world.0) - vp.w / 2.0 / cam.zoom,
        y: f64::from(world.1) - vp.h / 2.0 / cam.zoom,
        zoom: cam.zoom,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    fn vector(self) -> (f32, f32) {
        match self {
            Dir::Left => (-1.0, 0.0),
            Dir::Right => (1.0, 0.0),
            Dir::Up => (0.0, -1.0),
            Dir::Down => (0.0, 1.0),
        }
    }
}

/// Among `candidates` (indexes into `positions`), the one to go to from `from`
/// when the user presses an arrow key: within 60 degrees of the direction,
/// the nearest, with a small penalty for being off axis. `None` when nothing
/// lies that way.
pub fn nearest_in_direction(
    positions: &[(f32, f32)],
    from: usize,
    candidates: impl IntoIterator<Item = usize>,
    dir: Dir,
) -> Option<usize> {
    let (dx, dy) = dir.vector();
    let o = positions[from];
    let mut best: Option<(usize, f32)> = None;
    for c in candidates {
        if c == from {
            continue;
        }
        let (vx, vy) = (positions[c].0 - o.0, positions[c].1 - o.1);
        let len = (vx * vx + vy * vy).sqrt();
        if len < f32::EPSILON {
            continue;
        }
        let cos = (vx * dx + vy * dy) / len;
        if cos < 0.5 {
            continue;
        }
        let score = len * (2.0 - cos);
        if best.is_none_or(|(_, s)| score < s) {
            best = Some((c, score));
        }
    }
    best.map(|(c, _)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VP: Viewport = Viewport { w: 800.0, h: 600.0 };

    #[test]
    fn camera_roundtrip_and_zoom_keep_the_point_under_the_pointer() {
        let cam = Camera {
            x: 100.0,
            y: -50.0,
            zoom: 2.0,
        };
        let v = to_view(cam, (110.0, -40.0));
        assert_eq!(v, [20.0, 20.0]);
        let w = to_world(cam, v);
        assert!((w.0 - 110.0).abs() < 1e-4 && (w.1 + 40.0).abs() < 1e-4);
        let mut z = cam;
        z.zoom_at([300.0, 200.0], 1.5);
        let before = cam.to_scene([300.0, 200.0]);
        let after = z.to_scene([300.0, 200.0]);
        assert!((before[0] - after[0]).abs() < 1e-9 && (before[1] - after[1]).abs() < 1e-9);
    }

    #[test]
    fn radius_grows_with_degree_and_is_capped() {
        assert!(world_radius(0) < world_radius(4));
        assert!(world_radius(4) < world_radius(40));
        assert_eq!(world_radius(100_000), 16.0);
        assert!(screen_radius(4, 0.01) >= world_radius(4) * 0.55 - 1e-9);
        assert!(screen_radius(4, 100.0) <= world_radius(4) * 2.2 + 1e-9);
    }

    #[test]
    fn hit_testing_picks_the_nearest_visible_node() {
        let pos = [(0.0, 0.0), (10.0, 0.0), (500.0, 500.0)];
        let cam = Camera::default();
        let r = |_: usize| 4.0;
        // Two overlapping hit circles: the nearer centre wins.
        assert_eq!(hit_test(&pos, &[true; 3], r, cam, [8.0, 0.0]), Some(1));
        assert_eq!(hit_test(&pos, &[true; 3], r, cam, [2.0, 0.0]), Some(0));
        // A small node still has a 6 px hit radius.
        assert_eq!(hit_test(&pos, &[true; 3], r, cam, [0.0, 5.5]), Some(0));
        assert_eq!(hit_test(&pos, &[true; 3], r, cam, [0.0, 7.0]), None);
        // Hidden nodes cannot be hit.
        assert_eq!(
            hit_test(&pos, &[false, true, true], r, cam, [0.0, 0.0]),
            None
        );
        // Zoom and pan move the targets.
        let cam = Camera {
            x: 490.0,
            y: 490.0,
            zoom: 2.0,
        };
        assert_eq!(hit_test(&pos, &[true; 3], r, cam, [20.0, 20.0]), Some(2));
    }

    #[test]
    fn culling_keeps_what_is_visible() {
        assert!(node_in_view([10.0, 10.0], 3.0, VP));
        assert!(node_in_view([-2.0, 10.0], 3.0, VP), "overlaps the edge");
        assert!(!node_in_view([-10.0, 10.0], 3.0, VP));
        assert!(!node_in_view([100.0, 700.0], 3.0, VP));
        // A line crossing the view from far outside is kept.
        assert!(segment_in_view([-500.0, 300.0], [1500.0, 300.0], VP));
        assert!(!segment_in_view([-500.0, -20.0], [-10.0, -300.0], VP));
        assert!(!segment_in_view([900.0, 10.0], [1200.0, 400.0], VP));
        assert!(segment_in_view([700.0, 500.0], [900.0, 700.0], VP));
    }

    #[test]
    fn labels_follow_degree_rank_and_zoom() {
        assert!(label_budget(0.25) < label_budget(0.5));
        assert!(label_budget(0.5) < label_budget(1.0));
        assert_eq!(label_budget(2.0), usize::MAX);
        assert!(label_visible(0, 0.1, false), "the top hub is always named");
        assert!(!label_visible(300, 0.3, false));
        assert!(
            label_visible(300, 0.3, true),
            "hover and selection force it"
        );
        assert!(
            label_visible(300, 3.0, false),
            "close up everything is named"
        );
        assert_eq!(degree_ranks(&[1, 5, 5, 0]), vec![2, 0, 1, 3]);
    }

    #[test]
    fn fit_shows_every_visible_node() {
        let pos = [(-100.0, -50.0), (300.0, 250.0), (9000.0, 9000.0)];
        let cam = fit_camera(&pos, &[true, true, false], VP);
        for p in &pos[..2] {
            let v = to_view(cam, *p);
            assert!(
                v[0] >= 0.0 && v[0] <= VP.w && v[1] >= 0.0 && v[1] <= VP.h,
                "{v:?}"
            );
        }
        assert_eq!(fit_camera(&pos, &[false; 3], VP), Camera::default());
        assert_eq!(fit_camera(&[], &[], VP), Camera::default());
        let c = center_on(Camera::default(), (100.0, 100.0), VP);
        assert_eq!(to_view(c, (100.0, 100.0)), [400.0, 300.0]);
    }

    #[test]
    fn arrow_keys_go_to_the_nearest_node_that_way() {
        let pos = [
            (0.0, 0.0),    // 0 origin
            (50.0, 0.0),   // 1 right, near
            (200.0, 0.0),  // 2 right, far
            (-30.0, 5.0),  // 3 left
            (5.0, 80.0),   // 4 below
            (60.0, -60.0), // 5 up and right (45 degrees)
        ];
        let all = 0..pos.len();
        assert_eq!(
            nearest_in_direction(&pos, 0, all.clone(), Dir::Right),
            Some(1)
        );
        assert_eq!(
            nearest_in_direction(&pos, 0, all.clone(), Dir::Left),
            Some(3)
        );
        assert_eq!(
            nearest_in_direction(&pos, 0, all.clone(), Dir::Down),
            Some(4)
        );
        assert_eq!(nearest_in_direction(&pos, 0, all.clone(), Dir::Up), Some(5));
        assert_eq!(nearest_in_direction(&pos, 2, all.clone(), Dir::Right), None);
        assert_eq!(nearest_in_direction(&pos, 0, [2], Dir::Right), Some(2));
        assert_eq!(nearest_in_direction(&pos, 0, [2], Dir::Left), None);
    }
}
