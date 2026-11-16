# glyphdex-menubar

Menu bar helper: shows tasks due today and overdue for a vault, separate process from the app. Read-only on the vault (scans `.md` files, no SQLite index).

Run: `scripts/bundle-menubar-macos.sh`, then `"target/bundle/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar" /path/to/vault` (or set `GLYPHDEX_VAULT`).

Left click opens Glyphdex (`open -b dev.glyphdex.app --args <vault>`; args only reach a fresh launch). Right/ctrl click shows the menu. Counts follow `agenda.rs` (due date, else scheduled; open tasks only).

## Start at login (not installed)

LaunchAgent template for `~/Library/LaunchAgents/dev.glyphdex.app.menubar.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>dev.glyphdex.app.menubar</string>
  <key>ProgramArguments</key><array>
    <string>/Applications/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar</string>
    <string>/path/to/vault</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
</dict></plist>
```
