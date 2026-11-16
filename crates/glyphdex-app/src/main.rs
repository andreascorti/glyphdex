//! glyphdex desktop app, Phase 0: a gpui-component window rendering a
//! hardcoded sample note through the markdown `TextView`.
//!
//! Proves the stack (ADR 0001, ADR 0007): GPUI via gpui-kit, styled components,
//! light/dark following the OS. No vault, index, or canvas yet.

use gpui_kit::component::{ActiveTheme as _, Theme, text::TextView};
use gpui_kit::*;

const SAMPLE_NOTE: &str = include_str!("../assets/sample-note.md");

struct NoteView;

impl Render for NoteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div().size_full().p_8().child(
                    TextView::markdown("sample-note", SAMPLE_NOTE)
                        .selectable(true)
                        .scrollable(true),
                ),
            )
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        // Follow the OS light/dark appearance (requirement R5).
        Theme::sync_system_appearance(None, cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Glyphdex".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| NoteView))
            .expect("failed to open the glyphdex window");
        cx.activate(true);
    });
}
