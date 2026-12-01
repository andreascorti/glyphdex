//! User settings shared by the app, the menu bar helper and the MCP server:
//! `~/Library/Application Support/Glyphdex/config.json`.
//!
//! A "dex" is the folder of markdown notes Glyphdex shows (what Obsidian
//! calls a vault). Which dex to use, in order: an explicit path (CLI
//! argument), `GLYPHDEX_DEX` (or the older `GLYPHDEX_VAULT`), then `dex` in
//! the config file.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::okf::TypeRules;

/// Light / dark choice; `System` follows macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

/// How a note is edited: raw markdown, Obsidian-style live preview (syntax
/// hidden except on the caret line), or the older block-by-block editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditMode {
    Source,
    #[default]
    Live,
    /// The block editor (ADR 0008), kept until the live editor is complete.
    Blocks,
}

impl EditMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Live => "live",
            Self::Blocks => "blocks",
        }
    }

    /// Anything but `"source"` is the default, Live preview. The old block
    /// editor (`"blocks"`) is no longer offered: a saved choice of it opens
    /// Live preview.
    fn parse(s: &str) -> Self {
        match s {
            "source" => Self::Source,
            _ => Self::Live,
        }
    }
}

/// One OKF folder to type rule: notes under `folder` get `type_` (plan 17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OkfTypeRule {
    pub folder: String,
    pub type_: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The dex folder.
    pub dex: Option<PathBuf>,
    pub appearance: Appearance,
    /// The editing flavour Cmd+E opens.
    pub edit_mode: EditMode,
    /// Smart completion popups in the editors (on by default).
    pub autocomplete: bool,
    /// The formatting toolbar and the floating bar in the Edit mode (on by default).
    pub format_toolbar: bool,
    /// Folders open in the sidebar tree, so it looks the same on relaunch.
    pub tree_expanded: Vec<String>,
    /// How the tree orders the notes of each folder.
    pub tree_sort: crate::note_order::TreeSort,
    /// The id after `human:` in OKF verifications. `None` until set; read it
    /// with [`Config::okf_actor`], which falls back to the macOS short user name.
    pub okf_human_id: Option<String>,
    /// Folder to OKF `type` rules, in the order the user wrote them.
    pub okf_type_rules: Vec<OkfTypeRule>,
    /// Folders (vault relative) the MCP server hides from agents.
    pub agent_blocked_folders: Vec<String>,
    /// Serve MCP over local HTTP from the app (ADR 0012). Off by default.
    pub mcp_http: bool,
    /// The loopback port of the HTTP MCP server.
    pub mcp_http_port: u16,
    /// Bearer token the HTTP MCP server requires; `None` until first needed.
    pub mcp_http_token: Option<String>,
    /// The HTTP MCP server only reads and searches.
    pub mcp_http_read_only: bool,
    /// The AI command-line tool that writes the weekly update (ADR 0013), by
    /// id (`claude`, `kiro`). `None`, the default, keeps the feature off.
    pub ai_writer: Option<String>,
    /// The first-run setup wizard was finished or skipped.
    pub setup_done: bool,
    /// Check for a new version at launch and every 24 hours (ADR 0017). On by default.
    pub update_check: bool,
    /// Download an update as soon as it is found. Off by default.
    pub update_auto_download: bool,
    /// The version the user chose to skip: no chip for it.
    pub update_skipped_version: Option<String>,
    /// Show a macOS notification when an update is found. Off by default.
    pub update_notify: bool,
    /// Keys this version does not know, kept as they are on save.
    other: Map<String, Value>,
}

/// Default loopback port of the HTTP MCP server (unregistered, rarely taken).
pub const DEFAULT_MCP_PORT: u16 = 47615;

/// A fresh random bearer token: 32 bytes from the OS, hex encoded.
pub fn new_mcp_token() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `~/Library/Application Support/Glyphdex/config.json`; `None` without HOME.
pub fn default_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Glyphdex/config.json"))
}

impl Default for Config {
    fn default() -> Self {
        Config {
            dex: None,
            appearance: Appearance::default(),
            edit_mode: EditMode::default(),
            autocomplete: true,
            format_toolbar: true,
            tree_expanded: Vec::new(),
            tree_sort: crate::note_order::TreeSort::default(),
            okf_human_id: None,
            okf_type_rules: Vec::new(),
            agent_blocked_folders: Vec::new(),
            mcp_http: false,
            mcp_http_port: DEFAULT_MCP_PORT,
            mcp_http_token: None,
            mcp_http_read_only: false,
            ai_writer: None,
            setup_done: false,
            update_check: true,
            update_auto_download: false,
            update_skipped_version: None,
            update_notify: false,
            other: Map::new(),
        }
    }
}

impl Config {
    /// Read the file; a missing file is the default config, a broken one is
    /// an error (never silently replaced).
    pub fn load_from(path: &Path) -> std::io::Result<Config> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(e),
        };
        let v: Value = serde_json::from_str(&text).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        })?;
        let mut other = v.as_object().cloned().unwrap_or_default();
        let dex = other
            .remove("dex")
            .and_then(|d| d.as_str().map(PathBuf::from))
            .filter(|d| !d.as_os_str().is_empty());
        let appearance = other
            .remove("appearance")
            .and_then(|a| a.as_str().map(Appearance::parse))
            .unwrap_or_default();
        let edit_mode = other
            .remove("edit_mode")
            .and_then(|a| a.as_str().map(EditMode::parse))
            .unwrap_or_default();
        let autocomplete = other
            .remove("autocomplete")
            .and_then(|a| a.as_bool())
            .unwrap_or(true);
        let format_toolbar = other
            .remove("format_toolbar")
            .and_then(|a| a.as_bool())
            .unwrap_or(true);
        let tree_expanded = other
            .remove("tree_expanded")
            .and_then(|a| {
                a.as_array().map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default();
        let tree_sort = other
            .remove("tree_sort")
            .and_then(|a| a.as_str().map(crate::note_order::TreeSort::parse))
            .unwrap_or_default();
        let okf_human_id = other
            .remove("okf_human_id")
            .and_then(|a| a.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let okf_type_rules = other
            .remove("okf_type_rules")
            .and_then(|a| {
                a.as_array().map(|a| {
                    a.iter()
                        .filter_map(|r| {
                            Some(OkfTypeRule {
                                folder: r.get("folder")?.as_str()?.to_string(),
                                type_: r.get("type")?.as_str()?.to_string(),
                            })
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        let agent_blocked_folders = other
            .remove("agent_blocked_folders")
            .and_then(|a| {
                a.as_array().map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .map(|f| f.trim().trim_matches('/').to_string())
                        .filter(|f| !f.is_empty())
                        .collect()
                })
            })
            .unwrap_or_default();
        let mcp_http = other
            .remove("mcp_http")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        let mcp_http_port = other
            .remove("mcp_http_port")
            .and_then(|a| a.as_u64())
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p >= 1024)
            .unwrap_or(DEFAULT_MCP_PORT);
        let mcp_http_token = other
            .remove("mcp_http_token")
            .and_then(|a| a.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let mcp_http_read_only = other
            .remove("mcp_http_read_only")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        let ai_writer = other
            .remove("ai_writer")
            .and_then(|a| a.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let setup_done = other
            .remove("setup_done")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        let update_check = other
            .remove("update_check")
            .and_then(|a| a.as_bool())
            .unwrap_or(true);
        let update_auto_download = other
            .remove("update_auto_download")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        let update_skipped_version = other
            .remove("update_skipped_version")
            .and_then(|a| a.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let update_notify = other
            .remove("update_notify")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        Ok(Config {
            dex,
            appearance,
            edit_mode,
            autocomplete,
            format_toolbar,
            tree_expanded,
            tree_sort,
            okf_human_id,
            okf_type_rules,
            agent_blocked_folders,
            mcp_http,
            mcp_http_port,
            mcp_http_token,
            mcp_http_read_only,
            ai_writer,
            setup_done,
            update_check,
            update_auto_download,
            update_skipped_version,
            update_notify,
            other,
        })
    }

    /// The config at [`default_path`], default when missing or unreadable
    /// (the error is logged).
    pub fn load() -> Config {
        let Some(p) = default_path() else {
            return Config::default();
        };
        Config::load_from(&p).unwrap_or_else(|e| {
            eprintln!("glyphdex: settings not read ({e}); using defaults");
            Config::default()
        })
    }

    /// Write atomically (temp file then rename), creating the folder.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let mut map = self.other.clone();
        if let Some(d) = &self.dex {
            map.insert("dex".into(), json!(d.to_string_lossy()));
        }
        map.insert("appearance".into(), json!(self.appearance.as_str()));
        map.insert("tree_expanded".into(), json!(self.tree_expanded));
        // Written only when set, so a default config stays as it was.
        if self.tree_sort != crate::note_order::TreeSort::default() {
            map.insert("tree_sort".into(), json!(self.tree_sort.as_str()));
        }
        map.insert("edit_mode".into(), json!(self.edit_mode.as_str()));
        map.insert("autocomplete".into(), json!(self.autocomplete));
        // Written only when off, so a default config stays as it was.
        if !self.format_toolbar {
            map.insert("format_toolbar".into(), json!(false));
        }
        // Written only when set, so a default config stays as it was.
        if let Some(id) = &self.okf_human_id {
            map.insert("okf_human_id".into(), json!(id));
        }
        if !self.okf_type_rules.is_empty() {
            let rules: Vec<Value> = self
                .okf_type_rules
                .iter()
                .map(|r| json!({"folder": r.folder, "type": r.type_}))
                .collect();
            map.insert("okf_type_rules".into(), Value::Array(rules));
        }
        if !self.agent_blocked_folders.is_empty() {
            map.insert(
                "agent_blocked_folders".into(),
                json!(self.agent_blocked_folders),
            );
        }
        // Written only when set, so a default config stays as it was.
        if self.mcp_http {
            map.insert("mcp_http".into(), json!(true));
        }
        if self.mcp_http_port != DEFAULT_MCP_PORT {
            map.insert("mcp_http_port".into(), json!(self.mcp_http_port));
        }
        if let Some(t) = &self.mcp_http_token {
            map.insert("mcp_http_token".into(), json!(t));
        }
        if self.mcp_http_read_only {
            map.insert("mcp_http_read_only".into(), json!(true));
        }
        if self.setup_done {
            map.insert("setup_done".into(), json!(true));
        }
        if let Some(w) = &self.ai_writer {
            map.insert("ai_writer".into(), json!(w));
        }
        // Written only when they differ from the default, so an existing
        // config file stays as it was.
        if !self.update_check {
            map.insert("update_check".into(), json!(false));
        }
        if self.update_auto_download {
            map.insert("update_auto_download".into(), json!(true));
        }
        if let Some(v) = &self.update_skipped_version {
            map.insert("update_skipped_version".into(), json!(v));
        }
        if self.update_notify {
            map.insert("update_notify".into(), json!(true));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_string_pretty(&Value::Object(map))? + "\n",
        )?;
        // The token is a credential: keep the file private to the user.
        #[cfg(unix)]
        if self.mcp_http_token.is_some() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, path)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = default_path().ok_or_else(|| std::io::Error::other("HOME is not set"))?;
        self.save_to(&p)
    }

    /// The rules as the OKF view takes them. Rules with an empty folder or
    /// type are ignored.
    pub fn okf_type_rules(&self) -> TypeRules {
        TypeRules::new(
            self.okf_type_rules
                .iter()
                .filter(|r| !r.folder.trim().is_empty() && !r.type_.trim().is_empty())
                .map(|r| (r.folder.trim().to_string(), r.type_.trim().to_string()))
                .collect(),
        )
    }

    /// The id used after `human:`: the setting, else the macOS short user name.
    pub fn okf_human_id(&self) -> String {
        self.okf_human_id.clone().unwrap_or_else(short_user_name)
    }

    /// `human:<id>`, the actor written into `verified`.
    pub fn okf_actor(&self) -> String {
        format!("human:{}", self.okf_human_id())
    }
}

/// The login short name (`USER`, then `LOGNAME`), `user` when neither is set.
fn short_user_name() -> String {
    ["USER", "LOGNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "user".to_string())
}

/// The dex to open: `explicit` (a CLI argument), else the environment, else
/// the config.
pub fn resolve_dex(explicit: Option<PathBuf>, config: &Config) -> Option<PathBuf> {
    explicit
        .or_else(|| std::env::var_os("GLYPHDEX_DEX").map(PathBuf::from))
        .or_else(|| std::env::var_os("GLYPHDEX_VAULT").map(PathBuf::from))
        .or_else(|| config.dex.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_keeps_unknown_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/config.json");
        assert_eq!(
            Config::load_from(&p).unwrap(),
            Config::default(),
            "missing file"
        );
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            r#"{"dex":"/Users/a/My Dex","appearance":"dark","future":{"x":1}}"#,
        )
        .unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert_eq!(c.dex.as_deref(), Some(Path::new("/Users/a/My Dex")));
        assert_eq!(c.appearance, Appearance::Dark);
        c.appearance = Appearance::System;
        c.save_to(&p).unwrap();
        let again = Config::load_from(&p).unwrap();
        assert_eq!(again.appearance, Appearance::System);
        assert_eq!(again.dex, c.dex);
        assert!(std::fs::read_to_string(&p).unwrap().contains("\"future\""));
    }

    #[test]
    fn the_update_settings_default_round_trip_and_keep_old_files_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x"}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert!(c.update_check, "on by default");
        assert!(!c.update_auto_download && !c.update_notify);
        assert_eq!(c.update_skipped_version, None);
        // Saving defaults adds no update keys.
        c.save_to(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("update_"), "{text}");
        c.update_check = false;
        c.update_auto_download = true;
        c.update_notify = true;
        c.update_skipped_version = Some("0.3.0".into());
        c.save_to(&p).unwrap();
        let again = Config::load_from(&p).unwrap();
        assert!(!again.update_check && again.update_auto_download && again.update_notify);
        assert_eq!(again.update_skipped_version.as_deref(), Some("0.3.0"));
    }

    #[test]
    fn the_open_folders_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x","future":true}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert!(c.tree_expanded.is_empty(), "absent key");
        c.tree_expanded = vec!["A".into(), "A/B c".into()];
        c.save_to(&p).unwrap();
        let again = Config::load_from(&p).unwrap();
        assert_eq!(again.tree_expanded, ["A", "A/B c"]);
        assert!(std::fs::read_to_string(&p).unwrap().contains("future"));
        std::fs::write(&p, r#"{"tree_expanded":"nope"}"#).unwrap();
        assert!(Config::load_from(&p).unwrap().tree_expanded.is_empty());
        let c = Config {
            tree_sort: crate::note_order::TreeSort::Manual,
            ..Default::default()
        };
        c.save_to(&p).unwrap();
        assert_eq!(
            Config::load_from(&p).unwrap().tree_sort,
            crate::note_order::TreeSort::Manual
        );
    }

    #[test]
    fn the_edit_mode_round_trips_and_defaults_to_live() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x"}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert_eq!(c.edit_mode, EditMode::Live, "absent key");
        c.edit_mode = EditMode::Source;
        c.save_to(&p).unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("\"source\""));
        assert_eq!(Config::load_from(&p).unwrap().edit_mode, EditMode::Source);
        std::fs::write(&p, r#"{"edit_mode":"bogus"}"#).unwrap();
        assert_eq!(Config::load_from(&p).unwrap().edit_mode, EditMode::Live);
        std::fs::write(&p, r#"{"edit_mode":"blocks","future":1}"#).unwrap();
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.edit_mode, EditMode::Live, "the old block editor is gone");
        c.save_to(&p).unwrap();
        let saved = std::fs::read_to_string(&p).unwrap();
        assert!(
            saved.contains("\"live\"") && saved.contains("\"future\""),
            "{saved}"
        );
    }

    #[test]
    fn mcp_http_settings_default_off_round_trip_and_stay_private() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let c = Config::default();
        assert!(!c.mcp_http && c.mcp_http_token.is_none());
        assert_eq!(c.mcp_http_port, DEFAULT_MCP_PORT);
        c.save_to(&p).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("mcp_http"));
        let mut c = c;
        c.mcp_http = true;
        c.mcp_http_port = 50000;
        c.mcp_http_read_only = true;
        c.mcp_http_token = Some(new_mcp_token().unwrap());
        assert_eq!(c.mcp_http_token.as_ref().unwrap().len(), 64);
        c.save_to(&p).unwrap();
        assert_eq!(Config::load_from(&p).unwrap(), c);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "token file is user only");
        }
        std::fs::write(
            &p,
            r#"{"mcp_http":"yes","mcp_http_port":80,"mcp_http_token":"  "}"#,
        )
        .unwrap();
        let bad = Config::load_from(&p).unwrap();
        assert!(!bad.mcp_http, "bad bool: off");
        assert_eq!(
            bad.mcp_http_port, DEFAULT_MCP_PORT,
            "privileged port: default"
        );
        assert_eq!(bad.mcp_http_token, None, "blank token is unset");
    }

    #[test]
    fn format_toolbar_defaults_on_and_is_written_only_when_off() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x"}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert!(c.format_toolbar && Config::default().format_toolbar);
        c.save_to(&p).unwrap();
        assert!(
            !std::fs::read_to_string(&p)
                .unwrap()
                .contains("format_toolbar")
        );
        c.format_toolbar = false;
        c.save_to(&p).unwrap();
        assert!(!Config::load_from(&p).unwrap().format_toolbar);
        std::fs::write(&p, r#"{"format_toolbar":"nope"}"#).unwrap();
        assert!(Config::load_from(&p).unwrap().format_toolbar);
    }

    #[test]
    fn autocomplete_defaults_on_and_round_trips_with_unknown_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x","future":[1]}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert!(c.autocomplete, "absent key: on");
        assert!(Config::default().autocomplete);
        c.autocomplete = false;
        c.save_to(&p).unwrap();
        let saved = std::fs::read_to_string(&p).unwrap();
        assert!(
            saved.contains("\"autocomplete\": false") && saved.contains("\"future\""),
            "{saved}"
        );
        assert!(!Config::load_from(&p).unwrap().autocomplete);
        std::fs::write(&p, r#"{"autocomplete":"nope"}"#).unwrap();
        assert!(
            Config::load_from(&p).unwrap().autocomplete,
            "a bad value keeps the default"
        );
    }

    #[test]
    fn okf_settings_round_trip_default_to_unset_and_keep_unknown_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x","future":[1]}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert_eq!(c.okf_human_id, None);
        assert!(c.okf_type_rules.is_empty());
        assert!(c.okf_actor().starts_with("human:"), "derived at read time");
        c.save_to(&p).unwrap();
        let saved = std::fs::read_to_string(&p).unwrap();
        assert!(
            !saved.contains("okf_"),
            "a derived id and empty rules are never stored: {saved}"
        );

        c.okf_human_id = Some("ana".into());
        c.okf_type_rules = vec![
            OkfTypeRule {
                folder: "00 Archi notes/004 Nevio".into(),
                type_: "Architecture Note".into(),
            },
            OkfTypeRule {
                folder: "Meetings".into(),
                type_: "Meeting".into(),
            },
        ];
        c.save_to(&p).unwrap();
        let back = Config::load_from(&p).unwrap();
        assert_eq!(back.okf_human_id.as_deref(), Some("ana"));
        assert_eq!(back.okf_actor(), "human:ana");
        assert_eq!(back.okf_type_rules, c.okf_type_rules);
        assert!(std::fs::read_to_string(&p).unwrap().contains("\"future\""));
        let rules = back.okf_type_rules();
        assert_eq!(
            rules.type_for("00 Archi notes/004 Nevio/x.md"),
            Some("Architecture Note")
        );
        assert_eq!(rules.type_for("Other/x.md"), None);
    }

    #[test]
    fn bad_okf_settings_keep_the_defaults_and_bad_rules_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"okf_human_id":7,"okf_type_rules":"nope"}"#).unwrap();
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.okf_human_id, None);
        assert!(c.okf_type_rules.is_empty());
        std::fs::write(
            &p,
            r#"{"okf_human_id":"  ","okf_type_rules":[{"folder":"A","type":"T"},{"folder":"B"},3,{"folder":" ","type":"Z"}]}"#,
        )
        .unwrap();
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.okf_human_id, None, "blank is unset");
        assert_eq!(c.okf_type_rules.len(), 2, "malformed entries skipped");
        assert_eq!(
            c.okf_type_rules().0,
            vec![("A".to_string(), "T".to_string())],
            "blank folders are ignored by the view"
        );
    }

    #[test]
    fn setup_done_is_off_by_default_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let mut c = Config::default();
        assert!(!c.setup_done);
        c.save_to(&p).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("setup_done"));
        c.setup_done = true;
        c.save_to(&p).unwrap();
        assert!(Config::load_from(&p).unwrap().setup_done);
    }

    #[test]
    fn ai_writer_is_off_by_default_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        let mut c = Config::load_from(&p).unwrap();
        assert_eq!(c.ai_writer, None);
        c.save_to(&p).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("ai_writer"));
        c.ai_writer = Some("kiro".into());
        c.save_to(&p).unwrap();
        assert_eq!(
            Config::load_from(&p).unwrap().ai_writer.as_deref(),
            Some("kiro")
        );
    }

    #[test]
    fn blocked_folders_default_empty_roundtrip_and_clean_up() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, r#"{"dex":"/x"}"#).unwrap();
        let mut c = Config::load_from(&p).unwrap();
        assert!(c.agent_blocked_folders.is_empty());
        c.save_to(&p).unwrap();
        assert!(
            !std::fs::read_to_string(&p)
                .unwrap()
                .contains("agent_blocked"),
            "an empty list is never stored"
        );
        c.agent_blocked_folders = vec!["Private".into(), "Work/HR".into()];
        c.save_to(&p).unwrap();
        let back = Config::load_from(&p).unwrap();
        assert_eq!(back.agent_blocked_folders, c.agent_blocked_folders);
        std::fs::write(&p, r#"{"agent_blocked_folders":["/A/", " ", 3, "B"]}"#).unwrap();
        let c = Config::load_from(&p).unwrap();
        assert_eq!(c.agent_blocked_folders, vec!["A", "B"]);
        std::fs::write(&p, r#"{"agent_blocked_folders":"nope"}"#).unwrap();
        assert!(
            Config::load_from(&p)
                .unwrap()
                .agent_blocked_folders
                .is_empty()
        );
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_reset() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, "{not json").unwrap();
        assert!(Config::load_from(&p).is_err());
    }

    #[test]
    fn explicit_path_wins() {
        let c = Config {
            dex: Some("/cfg".into()),
            ..Config::default()
        };
        assert_eq!(resolve_dex(Some("/arg".into()), &c), Some("/arg".into()));
    }
}
