//! The MCP server over local HTTP, hosted by the app (ADR 0012): the Settings
//! section, and starting and stopping the server when the settings change.
//! The server and its checks are `glyphdex_mcp::http`; this file is the glue.

use glyphdex_core::Vault;
use glyphdex_core::config::{DEFAULT_MCP_PORT, new_mcp_token};
use glyphdex_mcp::http::{self, Handle, HttpConfig};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;

pub(super) struct McpHttpUi {
    port: Entity<InputState>,
    /// The running server; dropping it stops it.
    pub(super) running: Option<Handle>,
    /// Why it is not running although it is on.
    pub(super) error: Option<String>,
    _sub: Subscription,
}

impl McpHttpUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let port =
            cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_MCP_PORT.to_string()));
        let sub = cx.subscribe_in(
            &port,
            window,
            |this: &mut Workspace, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_mcp_http_port(cx);
                }
            },
        );
        Self {
            port,
            running: None,
            error: None,
            _sub: sub,
        }
    }

    /// Stop the server (the port is free when this returns).
    pub fn stop(&mut self) {
        self.running = None;
    }
}

/// The client config block for the current settings.
fn client_config(port: u16, token: &str) -> String {
    format!(
        "{{\n  \"mcpServers\": {{\n    \"glyphdex\": {{\n      \"type\": \"http\",\n      \"url\": \"http://127.0.0.1:{port}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {token}\" }}\n    }}\n  }}\n}}\n"
    )
}

impl Workspace {
    pub(super) fn mcp_http_sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let port = self.config.mcp_http_port.to_string();
        self.mcp
            .port
            .update(cx, |s, cx| s.set_value(port, window, cx));
    }

    /// Stop the server, then start it again when the settings ask for it.
    /// Called when the settings or the dex change.
    pub(super) fn restart_mcp_http(&mut self) {
        self.mcp.stop();
        self.mcp.error = None;
        if !self.config.mcp_http {
            return;
        }
        let Some(root) = self.vault_root().map(|p| p.to_path_buf()) else {
            self.mcp.error = Some("Choose a dex first".into());
            return;
        };
        if self.config.mcp_http_token.is_none() {
            let mut config = self.config.clone();
            match new_mcp_token() {
                Ok(t) => config.mcp_http_token = Some(t),
                Err(e) => {
                    self.mcp.error = Some(format!("Cannot create a token: {e}"));
                    return;
                }
            }
            if let Err(e) = self.save_config(&config) {
                self.mcp.error = Some(format!("Token not saved: {e}"));
                return;
            }
            self.config = config;
        }
        let token = self.config.mcp_http_token.clone().unwrap_or_default();
        let vault = match Vault::open(&root) {
            Ok(v) => v,
            Err(e) => {
                self.mcp.error = Some(format!("Cannot open the dex: {e}"));
                return;
            }
        };
        let server =
            glyphdex_mcp::server_from_config(vault, &self.config, self.config.mcp_http_read_only);
        match http::start(
            server,
            HttpConfig {
                port: self.config.mcp_http_port,
                token,
            },
        ) {
            Ok(h) => self.mcp.running = Some(h),
            Err(e) => {
                self.mcp.error = Some(format!(
                    "Cannot listen on 127.0.0.1:{}: {e}",
                    self.config.mcp_http_port
                ));
            }
        }
    }

    /// Release the port (before the workspace is replaced by another one).
    pub(super) fn stop_mcp_http(&mut self) {
        self.mcp.stop();
    }

    fn update_mcp_config(
        &mut self,
        what: &str,
        change: impl FnOnce(&mut glyphdex_core::config::Config),
        cx: &mut Context<Self>,
    ) {
        let mut config = self.config.clone();
        change(&mut config);
        if config == self.config {
            return;
        }
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("{what} not saved: {e}"));
        }
        self.config = config;
        self.restart_mcp_http();
        cx.notify();
    }

    pub fn set_mcp_http_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_mcp_config("MCP server setting", |c| c.mcp_http = on, cx);
    }

    pub fn set_mcp_http_read_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_mcp_config("MCP server setting", |c| c.mcp_http_read_only = on, cx);
    }

    pub fn commit_mcp_http_port(&mut self, cx: &mut Context<Self>) {
        let text = self.mcp.port.read(cx).value().trim().to_string();
        let port = if text.is_empty() {
            Some(DEFAULT_MCP_PORT)
        } else {
            text.parse::<u16>().ok().filter(|p| *p >= 1024)
        };
        match port {
            Some(p) => self.update_mcp_config("MCP port", |c| c.mcp_http_port = p, cx),
            None => {
                self.notice = Some("The port must be a number from 1024 to 65535".into());
                cx.notify();
            }
        }
    }

    /// A new token; the old one stops working at once and clients need the
    /// new config.
    pub fn new_mcp_http_token(&mut self, cx: &mut Context<Self>) {
        match new_mcp_token() {
            Ok(t) => {
                self.update_mcp_config("MCP token", |c| c.mcp_http_token = Some(t), cx);
                self.notice = Some("New token created: copy the config into your assistant".into());
            }
            Err(e) => self.notice = Some(format!("Cannot create a token: {e}")),
        }
        cx.notify();
    }

    pub fn copy_mcp_http_config(&mut self, cx: &mut Context<Self>) {
        match &self.config.mcp_http_token {
            Some(t) => {
                let text = client_config(self.config.mcp_http_port, t);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.notice = Some("MCP config copied (it contains the token)".into());
            }
            None => self.notice = Some("Turn the HTTP server on first".into()),
        }
        cx.notify();
    }

    pub(super) fn render_mcp_http_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on = self.config.mcp_http;
        let read_only = self.config.mcp_http_read_only;
        let status = match (&self.mcp.running, &self.mcp.error, on) {
            (Some(h), _, _) => format!("Listening on http://{}/mcp", h.addr()),
            (None, Some(e), true) => e.clone(),
            _ => "Off".to_string(),
        };
        let toggle = |id: &'static str, label: &'static str, active: bool| {
            Button::new(id)
                .label(label)
                .when_else(active, |b| b.primary(), |b| b.outline())
        };
        div()
            .id("mcp-http-settings")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("MCP server (HTTP)"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Lets an assistant on this Mac use your dex while Glyphdex runs. Local only, and every request needs the token. Copy the config into your assistant's MCP settings."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        toggle("mcp-http-on", "On", on).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_enabled(true, cx)),
                        ),
                    )
                    .child(
                        toggle("mcp-http-off", "Off", !on).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_enabled(false, cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.mcp.error.is_some() && on {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(110.0)).text_sm().child("Port"))
                    .child(div().w(px(120.0)).child(Input::new(&self.mcp.port).small()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Default {DEFAULT_MCP_PORT}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(110.0)).text_sm().child("Access"))
                    .child(
                        toggle("mcp-http-rw", "Read and write", !read_only).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_read_only(false, cx)),
                        ),
                    )
                    .child(
                        toggle("mcp-http-ro", "Read only", read_only).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_read_only(true, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("mcp-http-copy")
                            .label("Copy config")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.copy_mcp_http_config(cx))),
                    )
                    .child(
                        Button::new("mcp-http-token")
                            .label("New token")
                            .tooltip("The old token stops working at once")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.new_mcp_http_token(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    #[test]
    fn the_client_config_points_at_the_port_with_the_token() {
        let c = client_config(47615, "abc");
        let v: serde_json::Value = serde_json::from_str(&c).unwrap();
        let s = &v["mcpServers"]["glyphdex"];
        assert_eq!(s["type"], "http");
        assert_eq!(s["url"], "http://127.0.0.1:47615/mcp");
        assert_eq!(s["headers"]["Authorization"], "Bearer abc");
    }
}
