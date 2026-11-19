//! Zoom view of a drawing: the drawing alone over the whole window, read-only,
//! to look at a big diagram closely. Pinch or Cmd+scroll zooms, scrolling or
//! dragging pans, `=` / `-` zoom, `0` fits, Esc closes. "Edit drawing" opens
//! the canvas editor on it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use glyphdex_draw::scene::Scene;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

use super::Workspace;
use crate::canvas::{Mapper, paint_mapped, scene_extent};
use crate::canvas_tool::Camera;

/// One step of `=` / `-` and the toolbar buttons.
const ZOOM_STEP: f64 = 1.25;

pub(super) struct DrawingViewer {
    pub(super) id: String,
    scene: Arc<Scene>,
    /// Scene bounds `[x0, y0, x1, y1]` the fit uses.
    bounds: [f64; 4],
    /// `None` until the first paint knows the view size, then the camera.
    cam: Rc<Cell<Option<Camera>>>,
    /// The drawing area of the last paint.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where a drag to pan last was.
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
}

impl DrawingViewer {
    /// The zoom (view pixels per scene unit) once laid out.
    pub(super) fn zoom(&self) -> Option<f64> {
        self.cam.get().map(|c| c.zoom)
    }

    fn fit(&self) {
        if let Some(a) = self.area.get() {
            let (w, h) = (
                f64::from(f32::from(a.size.width)),
                f64::from(f32::from(a.size.height)),
            );
            self.cam.set(Some(Camera::fit(self.bounds, w, h)));
        }
    }

    /// Zoom by `factor` around `at` (window position), or the middle.
    fn zoom_by(&self, factor: f64, at: Option<Point<Pixels>>) {
        let (Some(mut cam), Some(a)) = (self.cam.get(), self.area.get()) else {
            return;
        };
        let at = at.unwrap_or(a.center()) - a.origin;
        cam.zoom_at(
            [f64::from(f32::from(at.x)), f64::from(f32::from(at.y))],
            factor,
        );
        self.cam.set(Some(cam));
    }

    fn pan(&self, dx: Pixels, dy: Pixels) {
        if let Some(mut cam) = self.cam.get() {
            cam.pan_view(f64::from(f32::from(dx)), f64::from(f32::from(dy)));
            self.cam.set(Some(cam));
        }
    }
}

impl Workspace {
    /// Show drawing `id` of the open note in the zoom view.
    pub fn open_drawing_viewer(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.note.scenes.get(id).cloned() else {
            self.notice = Some(format!("No drawing `{id}` in this note"));
            cx.notify();
            return;
        };
        let e = scene_extent(&scene);
        let bounds = e.map_or([0.0, 0.0, 400.0, 80.0], |e| [e.x0, e.y0, e.x1, e.y1]);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.viewer = Some(DrawingViewer {
            id: id.to_string(),
            scene,
            bounds,
            cam: Rc::new(Cell::new(None)),
            area: Rc::new(Cell::new(None)),
            drag: None,
            focus,
        });
        cx.notify();
    }

    pub fn close_drawing_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn viewer_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &self.viewer else { return };
        match ev.keystroke.key.as_str() {
            "escape" => return self.close_drawing_viewer(window, cx),
            "=" | "+" => v.zoom_by(ZOOM_STEP, None),
            "-" => v.zoom_by(1.0 / ZOOM_STEP, None),
            "0" => v.fit(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_drawing_viewer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = self.viewer.as_ref()?;
        let theme = cx.theme().clone();
        let (scene, cam, area, bounds) = (v.scene.clone(), v.cam.clone(), v.area.clone(), v.bounds);
        let surface = canvas(
            |_, _, _| (),
            move |b, (), window, cx| {
                area.set(Some(b));
                let c = cam.get().unwrap_or_else(|| {
                    let (w, h) = (
                        f64::from(f32::from(b.size.width)),
                        f64::from(f32::from(b.size.height)),
                    );
                    Camera::fit(bounds, w, h)
                });
                cam.set(Some(c));
                paint_mapped(&scene, &Mapper::camera(b, c.x, c.y, c.zoom), window, cx);
            },
        )
        .size_full();
        let pct = v
            .zoom()
            .map_or(String::new(), |z| format!("{:.0}%", z * 100.0));
        let tool = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id)
                .icon(Icon::new(icon))
                .tooltip(tip)
                .ghost()
                .small()
        };
        let edit_id = v.id.clone();
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Pinch or Cmd+scroll to zoom, drag to move, 0 to fit, Esc to close"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        tool("viewer-zoom-out", IconName::ZoomOut, "Zoom out (-)").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(v) = &this.viewer {
                                    v.zoom_by(1.0 / ZOOM_STEP, None);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(div().w(px(48.0)).text_center().text_sm().child(pct))
                    .child(
                        tool("viewer-zoom-in", IconName::ZoomIn, "Zoom in (=)").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(v) = &this.viewer {
                                    v.zoom_by(ZOOM_STEP, None);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        tool("viewer-fit", IconName::Maximize, "Fit (0)").on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(v) = &this.viewer {
                                    v.fit();
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        Button::new("viewer-edit")
                            .label("Edit drawing")
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let id = edit_id.clone();
                                this.close_drawing_viewer(window, cx);
                                this.open_canvas(&id, window, cx);
                            })),
                    )
                    .child(tool("viewer-close", IconName::X, "Close (Esc)").on_click(
                        cx.listener(|this, _, window, cx| this.close_drawing_viewer(window, cx)),
                    )),
            );
        let area = div()
            .id("viewer-area")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .bg(theme.background)
            .track_focus(&v.focus)
            .cursor(if v.drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .on_key_down(cx.listener(Self::viewer_key))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let Some(v) = &this.viewer else { return };
                let d = ev.delta.pixel_delta(px(16.0));
                if ev.modifiers.platform || ev.modifiers.control {
                    let f = (1.0 + f64::from(f32::from(d.y)) * 0.01).clamp(0.5, 2.0);
                    v.zoom_by(f, Some(ev.position));
                } else {
                    v.pan(d.x, d.y);
                }
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                if let Some(v) = &this.viewer {
                    v.zoom_by(f64::from(1.0 + ev.delta).clamp(0.5, 2.0), Some(ev.position));
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if let Some(v) = this.viewer.as_mut() {
                        v.drag = Some(ev.position);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some(v) = this.viewer.as_mut() else {
                    return;
                };
                let Some(last) = v.drag else { return };
                if !ev.dragging() {
                    v.drag = None;
                    return cx.notify();
                }
                let d = ev.position - last;
                v.pan(-d.x, -d.y);
                v.drag = Some(ev.position);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(v) = this.viewer.as_mut() {
                        v.drag = None;
                    }
                    cx.notify();
                }),
            )
            .child(surface);
        Some(
            div()
                .id("drawing-viewer")
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .bg(theme.background)
                .child(bar)
                .child(area)
                .into_any_element(),
        )
    }
}
