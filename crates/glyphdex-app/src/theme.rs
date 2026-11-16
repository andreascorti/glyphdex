//! The Glyphdex theme: light and dark variants of gpui-component's theme,
//! built on the sky blue of the logo gradient's right side (`#52B1F7`,
//! between the brand's electric blue `#4F7CFF` and cyan `#38BDF8`), with a
//! deeper `#1677C9` where white text sits on it (light-mode buttons, links). Colours the file leaves out keep
//! gpui-component's defaults. The app follows the macOS appearance, live.

use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};

const THEMES: &str = include_str!("../assets/themes/glyphdex.json");
pub const LIGHT: &str = "Glyphdex Light";
pub const DARK: &str = "Glyphdex Dark";

/// Register the Glyphdex themes and make them the light and dark themes.
/// Call once after `gpui_kit::init`, then follow the system appearance.
pub fn init(cx: &mut App) {
    if let Err(e) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEMES) {
        eprintln!("glyphdex: theme not loaded, using the defaults: {e}");
        return;
    }
    let themes = ThemeRegistry::global(cx).themes();
    let (Some(light), Some(dark)) = (themes.get(LIGHT).cloned(), themes.get(DARK).cloned()) else {
        return;
    };
    Theme::update(cx, |t| {
        t.light_theme = Rc::clone(&light);
        t.dark_theme = Rc::clone(&dark);
    });
}

/// Switch to `mode`, keeping the Glyphdex colours.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
}

/// Whether the app follows the macOS appearance (Settings: System).
static FOLLOW_SYSTEM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// macOS switched light/dark: follow it unless the user picked one.
pub fn system_changed(mode: ThemeMode, cx: &mut App) {
    if FOLLOW_SYSTEM.load(std::sync::atomic::Ordering::Relaxed) {
        apply(mode, cx);
    }
}

/// Apply the Settings choice; `system` is the current macOS appearance.
pub fn set_appearance(choice: glyphdex_core::config::Appearance, system: ThemeMode, cx: &mut App) {
    use glyphdex_core::config::Appearance;
    FOLLOW_SYSTEM.store(
        choice == Appearance::System,
        std::sync::atomic::Ordering::Relaxed,
    );
    apply(
        match choice {
            Appearance::System => system,
            Appearance::Light => ThemeMode::Light,
            Appearance::Dark => ThemeMode::Dark,
        },
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use gpui_kit::component::ActiveTheme as _;
    use std::prelude::v1::test;

    #[gpui_kit::test]
    fn both_variants_load_with_the_brand_sidebar(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            apply(ThemeMode::Light, cx);
            let light = cx.theme().sidebar;
            assert!(!cx.theme().is_dark());
            assert_ne!(light, cx.theme().background, "sidebar is tinted");
            apply(ThemeMode::Dark, cx);
            assert!(cx.theme().is_dark());
            // Sky blue #52b1f7 as the accent, a deep blue-ink sidebar.
            let sky: gpui_kit::Hsla = gpui_kit::rgb(0x52b1f7).into();
            let ring = cx.theme().ring;
            assert!(
                (ring.h - sky.h).abs() < 0.01 && (ring.l - sky.l).abs() < 0.01,
                "{ring:?}"
            );
            assert!(cx.theme().sidebar.l < 0.15, "dark sidebar");
            assert!(cx.theme().foreground.l > 0.8, "light text on dark");
        });
    }
}
