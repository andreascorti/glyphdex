# brand assets

The user supplied the brand package in `assets/`, with its own guide (`assets/README.md`, `assets/brand/Brand-Guidelines.md`). Those two files are the authority; this page only records how the app and the build use them. The previous package is kept, unused, in `assets/old_brand/`.

## The mark

A custom G rune that combines a glyph or inscription mark, a personal knowledge index, and an orbit suggesting connected ideas and AI assistance. Palette and gradients are defined in `assets/brand/Brand-Guidelines.md` (ink `#17152B`, violet `#8B5CF6`, magenta `#C026D3`, electric blue `#4F7CFF`, cyan `#38BDF8`).

## Files (relative to `assets/`)

| File / folder | Use |
|---|---|
| `logo/glyphdex-symbol.svg` | vector master of the symbol; source of the in-app mark |
| `logo/glyphdex-symbol-white.svg`, `-black.svg` | single-colour variants |
| `logo/glyphdex-symbol-256/512/1024/2048.png` | transparent symbol exports |
| `logo/glyphdex-wordmark.svg`, `.png` | website headers and marketing |
| `app-icon/Glyphdex-AppIcon-1024.png` | 1024 px macOS icon source |
| `app-icon/Glyphdex.iconset/` | macOS icon exports; `scripts/png-to-icns.py` packages canonical sizes into `Glyphdex.icns` |
| `web/` | favicons, `glyphdex-mark.svg`, `site.webmanifest` for a future website |

## How the app and the build use them

- **Dock and Finder icon:** `scripts/bundle-macos.sh` packages the supplied PNG sizes into an ICNS file in the app bundle. The iconset also contains noncanonical legacy sizes, so the build selects standard macOS sizes directly instead of passing the folder to `iconutil`.
- **Menu bar helper:** the release bundle nests `Glyphdex Menu.app` under `Glyphdex.app/Contents/Helpers`; the main app starts it automatically. Its status item uses the supplied monochrome template image at `crates/glyphdex-menubar/assets/menubarTemplate@2x.png`, which macOS tints for the current menu bar appearance.
- **Sidebar mark:** `crates/glyphdex-app/assets/brand/glyphdex-symbol-48.png`, exported from `logo/glyphdex-symbol.svg` at 48 px and shown at 24 px (retina 2x):
  ```
  rsvg-convert -w 48 -h 48 assets/logo/glyphdex-symbol.svg -o crates/glyphdex-app/assets/brand/glyphdex-symbol-48.png
  ```
  It is exported at the display size on purpose. GPUI rasterizes an SVG image at about 1024 px and then scales it down, and a large image shrunk this far looked poor in an earlier attempt. Note: the current `logo/glyphdex-symbol.svg` wraps an embedded 1024 px PNG rather than vector paths, so this export is a high-quality downscale of that raster; a direct `sips` downscale of `logo/glyphdex-symbol-256.png` was compared at 4x zoom and looked the same. Re-run the command above whenever the symbol is regenerated.

## Rules (from the guidelines)

- Do not stretch, rotate, outline or add effects to the mark.
- Keep clear space around the symbol of at least 12% of its width.
- Use the supplied masters and exports; never redraw the mark. Re-exporting a master at another size is fine.
