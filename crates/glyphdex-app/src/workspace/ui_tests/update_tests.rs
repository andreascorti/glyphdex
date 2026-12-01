//! UI tests for the in-app update surfaces: the status bar chip, the dialog
//! and the Settings section. The service never touches the network or the real
//! home here: it is built on a temp folder and its status is set directly.
use super::*;
use crate::updates::{GlobalUpdates, Status, UpdateService};
use glyphdex_update::check::Release;
use glyphdex_update::flow::Dirs;
use glyphdex_update::manifest::PlatformEntry;

fn release(v: &str) -> Release {
    Release {
        version: v.into(),
        notes: "- feat: a thing\n- fix: another".into(),
        pub_date: None,
        entry: PlatformEntry {
            url: "https://x.test/a".into(),
            sha256: "a".repeat(64),
            size: 1000,
            signature: "s".into(),
        },
        key_b64: String::new(),
    }
}

fn draw(cx: &mut TestAppContext, f: &Fixture) {
    cx.update_window(f.window, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
}

fn install_service(cx: &mut TestAppContext, f: &Fixture) -> Entity<UpdateService> {
    let dirs = Dirs {
        support: f.dir.join("update-support"),
        downloads: f.dir.join("update-cache"),
    };
    with_ws(cx, f, |_, _, cx| {
        let svc = cx.new(|_| UpdateService::with_dirs(&Default::default(), Some(dirs)));
        cx.set_global(GlobalUpdates(svc.clone()));
        svc
    })
}

#[gpui_kit::test]
fn the_chip_shows_on_every_view_when_an_update_is_available(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-chip", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.update_summary(cx).chip.is_none(), "nothing to say yet");
        assert!(ws.render_status_bar(cx).is_none() == (ws.view != View::Note));
    });
    svc.update(cx, |s, cx| {
        s.status = Status::Available(release("9.9.9"));
        cx.notify();
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        assert_eq!(
            ws.update_summary(cx).chip.unwrap().label,
            "Update available"
        );
        // Home has no note, and still gets a bar for the chip.
        ws.go_home(window, cx);
        assert_eq!(ws.view, View::Home);
        assert!(ws.render_status_bar(cx).is_some());
    });
    draw(cx, &f);
}

#[gpui_kit::test]
fn the_dialog_opens_and_skipping_a_version_is_remembered(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-dialog", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    svc.update(cx, |s, cx| {
        s.status = Status::Available(release("9.9.9"));
        s.set_dialog(true, cx);
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.render_update_dialog(cx).is_some());
        ws.skip_update("9.9.9".into(), cx);
        assert_eq!(ws.config.update_skipped_version.as_deref(), Some("9.9.9"));
        assert!(ws.render_update_dialog(cx).is_none(), "closed by skipping");
        assert!(
            ws.update_summary(cx).chip.is_none(),
            "no chip for a skipped version"
        );
        ws.clear_skipped_update(cx);
        assert_eq!(ws.config.update_skipped_version, None);
    });
    assert_eq!(svc.read_with(cx, |s, _| s.status.clone()), Status::UpToDate);
    draw(cx, &f);
}

#[gpui_kit::test]
fn the_settings_toggles_change_the_config_and_the_service(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-settings", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    with_ws(cx, &f, |ws, window, cx| ws.open_settings(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.config.update_check, "on by default");
        ws.set_update_check(false, cx);
        ws.set_update_auto_download(true, cx);
        ws.set_update_notify(true, cx);
        assert!(!ws.config.update_check);
        assert!(ws.config.update_auto_download && ws.config.update_notify);
    });
    let prefs = svc.read_with(cx, |s, _| s.prefs.clone());
    assert!(!prefs.check && prefs.auto_download && prefs.notify);
    draw(cx, &f);
}

#[gpui_kit::test]
fn check_now_outside_an_installed_app_says_so(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-dev", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.check_updates_now(cx));
    match svc.read_with(cx, |s, _| s.status.clone()) {
        Status::Errored(m) => assert!(m.contains("installed app"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[gpui_kit::test]
fn about_opens_checks_and_hands_an_update_to_the_update_dialog(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-about", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.render_about_dialog(cx).is_none(), "closed at first");
        // Nothing on offer: the menu bar line leads to About.
        ws.show_updates(cx);
        assert!(ws.render_about_dialog(cx).is_some());
        // The Check for Updates button in About.
        ws.check_updates_now(cx);
    });
    draw(cx, &f);
    // This test build is not an installed app, so the result is an error line.
    match svc.read_with(cx, |s, _| s.status.clone()) {
        Status::Errored(m) => assert!(m.contains("installed app"), "{m}"),
        other => panic!("{other:?}"),
    }
    svc.update(cx, |s, cx| {
        s.status = Status::Available(release("9.9.9"));
        cx.notify();
    });
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.render_update_dialog(cx).is_none());
        ws.show_update_from_about(cx);
        assert!(ws.render_about_dialog(cx).is_none(), "About closed");
        assert!(ws.render_update_dialog(cx).is_some(), "update dialog open");
        ws.close_about(cx);
    });
    draw(cx, &f);
}

#[gpui_kit::test]
fn the_menu_bar_line_leads_to_the_dialog_when_a_version_is_on_offer(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-link", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    svc.update(cx, |s, cx| {
        s.status = Status::Available(release("9.9.9"));
        cx.notify();
    });
    with_ws(cx, &f, |ws, _, cx| {
        ws.show_updates(cx);
        assert!(ws.render_about_dialog(cx).is_none());
        assert!(ws.render_update_dialog(cx).is_some());
    });
    draw(cx, &f);
}

fn every_status() -> Vec<Status> {
    let staged = glyphdex_update::flow::Staged {
        version: "9.9.9".into(),
        app: "a".into(),
        archive: "b".into(),
    };
    vec![
        Status::Idle,
        Status::Checking,
        Status::UpToDate,
        Status::Available(release("9.9.9")),
        Status::Downloading {
            release: release("9.9.9"),
            done: 460,
            total: 1000,
        },
        Status::ReadyToRestart(staged),
        Status::Installing,
        Status::Manual {
            version: "9.9.9".into(),
            reason: "r".into(),
        },
        Status::Errored("offline".into()),
    ]
}

#[gpui_kit::test]
fn every_surface_shows_the_same_status_for_each_state(cx: &mut TestAppContext) {
    let f = setup(cx, "upd-same", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    let last = Some(crate::updates::now_secs() - 120);
    for status in every_status() {
        let s = status.clone();
        svc.update(cx, |svc, cx| {
            svc.status = s;
            svc.last_check = last;
            svc.enabled = true;
            cx.notify();
        });
        let sum = with_ws(cx, &f, |ws, _, cx| ws.update_summary(cx));
        // What the menu bar helper reads: the state file the service writes,
        // through its JSON, worded by the same function.
        let file: glyphdex_update::state::StateFile =
            serde_json::from_slice(&serde_json::to_vec(&status.to_state_file(last)).unwrap())
                .unwrap();
        let now = crate::updates::now_secs();
        assert_eq!(
            sum.tip,
            file.headline(now),
            "{status:?}: tooltip and menu bar line"
        );
        assert_eq!(
            sum.chip.as_ref().map(|c| (c.label.clone(), c.urgent)),
            file.chip(),
            "{status:?}: chip"
        );
        assert_eq!(
            sum.line,
            file.detail(&svc.read_with(cx, |s, _| s.current.clone()), true, now)
        );
        // About and Settings show the headline inside their line.
        let h = sum.tip.clone().unwrap_or_else(|| "Not checked yet".into());
        assert!(sum.line.contains(&h), "{status:?}: {} in {}", h, sum.line);
        // A chip exists exactly when there is something to act on.
        assert_eq!(
            sum.chip.is_some(),
            matches!(
                status,
                Status::Available(_)
                    | Status::Downloading { .. }
                    | Status::ReadyToRestart(_)
                    | Status::Installing
                    | Status::Manual { .. }
            )
        );
    }
}

#[gpui_kit::test]
fn release_notes_appear_in_the_update_dialog_and_about_and_settings_lead_to_it(
    cx: &mut TestAppContext,
) {
    let f = setup(cx, "upd-notes", &[("a.md", "# a\n")]);
    let svc = install_service(cx, &f);
    for status in [
        Status::Available(release("9.9.9")),
        Status::Downloading {
            release: release("9.9.9"),
            done: 1,
            total: 2,
        },
    ] {
        svc.update(cx, |s, cx| {
            s.status = status.clone();
            s.enabled = true;
            s.dialog_open = true;
            cx.notify();
        });
        with_ws(cx, &f, |ws, _, cx| {
            ws.open_about(cx);
            // One summary feeds the dialog and About: same panel, same notes.
            let panel = ws.update_summary(cx).panel.expect("a panel");
            assert!(
                panel.notes.iter().any(|n| n.text().contains("a thing")),
                "{status:?}"
            );
            assert!(panel.notes.iter().any(|n| n.text().contains("another")));
            assert_eq!(panel.version.as_deref(), Some("9.9.9"));
            // The update dialog renders the panel (it carries the notes).
            let summary = ws.update_summary(cx);
            assert!(ws.render_update_panel(&summary, cx).is_some());
            assert!(ws.render_update_dialog(cx).is_some(), "update dialog");
            // About shows the shared line and offers Show, no embedded notes.
            assert!(ws.render_about_dialog(cx).is_some(), "About");
            assert!(summary.line.contains(&summary.tip.clone().unwrap()));
            // Show closes About and opens that same dialog.
            ws.show_update_from_about(cx);
            assert!(!ws.about_open, "About closed");
            assert!(ws.render_update_dialog(cx).is_some(), "dialog after Show");
        });
        draw(cx, &f);
    }
}
