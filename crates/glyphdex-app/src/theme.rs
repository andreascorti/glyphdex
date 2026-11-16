//! The Glyphdex theme: light and dark variants of gpui-component's theme,
//! tinted with the brand palette (`assets/brand/Brand-Guidelines.md`: ink
//! `#17152B`, violet `#8B5CF6`). Colours the file leaves out keep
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

/// Switch to `mode`, keeping the Glyphdex colours (used when macOS switches).
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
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
            // Brand ink #17152b as the dark sidebar.
            let ink: gpui_kit::Hsla = gpui_kit::rgb(0x17152b).into();
            let s = cx.theme().sidebar;
            assert!(
                (s.l - ink.l).abs() < 0.01 && (s.h - ink.h).abs() < 0.01,
                "{s:?}"
            );
            assert!(cx.theme().foreground.l > 0.8, "light text on dark");
        });
    }
}
