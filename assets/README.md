# Glyphdex Brand Asset Package

This package contains editable SVG masters, transparent PNG exports, a macOS iconset, web favicons, and brand guidelines.

## Install into your project
Copy the contents of this folder into:
`/Users/ascorti/personal_project/glyphdex/assets`

## Build macOS .icns (run on macOS)
```bash
iconutil -c icns assets/app-icon/Glyphdex.iconset -o assets/app-icon/Glyphdex.icns
```

The app iconset includes standard 1x and 2x sizes. For Xcode, use the 1024px PNG as the source for an AppIcon asset catalog, or import the generated `.icns` where appropriate.
