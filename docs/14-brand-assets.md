# brand assets

The user supplied the logo and a tailored macOS icon kit. These are the color and icon authority; do not regenerate or reconstruct them as vectors. Raster exports from the supplied image are the approved appearance.

## The mark

A stylized G rune (the glyph) with an orbital ring and a central sparkle, in a luminous violet / magenta / cyan / electric-blue gradient over a deep navy rounded app tile. The cosmic theme nods to the name's origin without being literal, and reads at small sizes.

## Files (in `assets/brand/`, supplied by the user)

Moved from the project root to `assets/brand/` in Phase 0. Paths below are relative to that folder.

| File / folder | Format | Use |
|---|---|---|
| `Glyphdex.iconset/` | 10 PNGs, 16-512 at 1x/2x | macOS app icon source. `iconutil -c icns Glyphdex.iconset -o Glyphdex.icns` builds the bundle icon. Verified to convert cleanly (ic12). |
| `GlyphdexAppIcon.appiconset/` | Xcode asset catalog, 1024 | only if wrapped in an Xcode project; not needed for a pure-Cargo GPUI build |
| `png/glyphdex-icon-1024.png` | 1024 master | source for any resize |
| `glyphdex-wordmark.svg`, `glyphdex-wordmark-dark.svg` | wordmark | README, docs, about screen. Light = dark lettering; dark = pale lettering |
| `png/glyphdex-wordmark.png`, `-dark.png` | wordmark raster | where SVG is inconvenient |
| `png/favicon-16.png`, `favicon-32.png`, `apple-touch-icon-180.png` | web icons | a future web/landing page |
| `source-reference.png`, `reference-icon-crop.png` | originals | the untouched supplied image and the isolated tile; color authority |

## Brand colors

Luminous violet, magenta, cyan, and electric blue gradient over very deep navy. The supplied image is the color authority: its transitions include glow and shading, not a flat gradient, so sample from the image rather than hardcoding hex stops. The app's dark theme should sit naturally against the deep-navy tile.

## How the build uses them

- The macOS app icon for the GPUI/Cargo bundle comes from `Glyphdex.icns`, built from `Glyphdex.iconset/` with `iconutil`. The Xcode `.appiconset` is not used for a pure-Cargo build.
- `scripts/bundle-macos.sh [debug|release]` builds the app, builds `Glyphdex.icns` from the iconset, and assembles `target/bundle/Glyphdex.app` (Info.plist with `CFBundleIconFile`, ad-hoc signed). A bare `cargo run` binary has no Dock icon on macOS; only the bundle does.
- The wordmark SVGs are the in-app About and the README logo.

## Rule

Do not regenerate the icon or wordmark from scratch, and do not reconstruct them as hand-drawn vectors. They are approved raster exports of the user's supplied image. Resize from the 1024 master or the iconset; never redraw.
