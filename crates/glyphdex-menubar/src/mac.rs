//! AppKit glue: accessory app, NSStatusItem, NSMenu, refresh timer.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use chrono::Local;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSWorkspace,
};
use objc2_foundation::{
    NSAttributedString, NSData, NSMutableAttributedString, NSNotificationCenter, NSObject,
    NSObjectProtocol, NSRange, NSSize, NSString, NSTimer, ns_string,
};

use crate::counts::{Agenda, Card, Counts, agenda};

/// Bundle id of the main app, see `scripts/bundle-macos.sh`.
const APP_BUNDLE_ID: &str = "dev.glyphdex.app";
const ICON: &[u8] = include_bytes!("../assets/menubarTemplate@2x.png");
/// Cards shown per group; the rest are summarised in one line.
const MAX_CARDS: usize = 8;
/// Longest task text on a card before it is cut with an ellipsis.
const MAX_TEXT: usize = 64;

struct State {
    /// The dex given on the command line; `None` follows Settings.
    explicit: Option<PathBuf>,
    /// The dex shown now.
    vault: Option<PathBuf>,
    item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    target: Retained<Target>,
    /// The cards in the open menu, indexed by their item's tag.
    cards: Vec<Card>,
    /// A short message for the top of the menu, with when it was set.
    notice: Option<(String, Instant)>,
    /// Watchers on the dex and the settings file, and the dex they watch.
    watch: Option<crate::watch::Watch>,
    watched: Option<PathBuf>,
}

/// A file event refresh is queued on the main thread and not yet run: further
/// bursts do not queue a second one.
static FS_PENDING: AtomicBool = AtomicBool::new(false);

/// The menu target, handed to the watcher thread only to call
/// `performSelectorOnMainThread:` on it (thread safe); it lives for the whole
/// process (held by STATE and the timer).
struct MainTarget(*const AnyObject);
unsafe impl Send for MainTarget {}
impl MainTarget {
    fn refresh_on_main_thread(&self) {
        // SAFETY: see the type; AppKit work happens only on the main thread.
        unsafe {
            let _: () = msg_send![
                &*self.0,
                performSelectorOnMainThread: sel!(refreshFs:),
                withObject: None::<&AnyObject>,
                waitUntilDone: false
            ];
        }
    }
}

fn start_watch(target: &Target, dex: Option<&Path>) -> crate::watch::Watch {
    let t = MainTarget(target as *const Target as *const AnyObject);
    let cfg = glyphdex_core::config::default_path();
    let update_state = crate::updates::state_path();
    let files: Vec<&Path> = [cfg.as_deref(), update_state.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    crate::watch::start(dex, &files, crate::watch::DEBOUNCE, move || {
        if !FS_PENDING.swap(true, Ordering::SeqCst) {
            t.refresh_on_main_thread();
        }
    })
}

/// How long a notice stays at the top of the menu.
const NOTICE_SECS: u64 = 30;

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GlyphdexMenuTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(openApp:))]
        fn open_app_action(&self, _sender: Option<&AnyObject>) {
            open_link(None);
        }

        /// A task card: open its note in Glyphdex.
        #[unsafe(method(openCard:))]
        fn open_card(&self, sender: Option<&AnyObject>) {
            let Some(tag) = sender
                .and_then(|s| s.downcast_ref::<NSMenuItem>())
                .map(|mi| mi.tag())
            else {
                return;
            };
            let note = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .and_then(|s| s.cards.get(tag as usize).map(|c| c.note.clone()))
            });
            if let Some(note) = note {
                open_link(Some(&note));
            }
        }

        /// A card's "Mark as done": tick the task in its note, then refresh.
        #[unsafe(method(completeCard:))]
        fn complete_card(&self, sender: Option<&AnyObject>) {
            let Some(tag) = sender
                .and_then(|s| s.downcast_ref::<NSMenuItem>())
                .map(|mi| mi.tag())
            else {
                return;
            };
            let job = STATE.with(|s| {
                let s = s.borrow();
                let s = s.as_ref()?;
                Some((s.vault.clone()?, s.cards.get(tag as usize)?.clone()))
            });
            let Some((vault, card)) = job else { return };
            let today = Local::now().date_naive();
            match crate::complete::complete_task(&vault, &card, today) {
                Ok(()) => eprintln!("glyphdex-menubar: completed {}:{}", card.note, card.line + 1),
                Err(e) => {
                    eprintln!("glyphdex-menubar: cannot complete {}: {e:?}", card.note);
                    let msg = match e {
                        crate::complete::CompleteError::Changed => crate::complete::CHANGED,
                        crate::complete::CompleteError::Io(io) => {
                            eprintln!("glyphdex-menubar: io error: {io}");
                            "Could not save the note"
                        }
                    };
                    STATE.with(|s| {
                        if let Some(s) = s.borrow_mut().as_mut() {
                            s.notice = Some((msg.to_string(), Instant::now()));
                        }
                    });
                }
            }
            refresh(self.mtm(), "task completed");
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            open_url(glyphdex_core::open_url::SETTINGS_LINK);
        }

        #[unsafe(method(openUpdates:))]
        fn open_updates(&self, _sender: Option<&AnyObject>) {
            open_url(glyphdex_core::open_url::UPDATES_LINK);
        }

        #[unsafe(method(openReview:))]
        fn open_review(&self, _sender: Option<&AnyObject>) {
            open_url(glyphdex_core::open_url::REVIEW_LINK);
        }

        #[unsafe(method(refreshTimer:))]
        fn refresh_timer(&self, _sender: Option<&AnyObject>) {
            refresh(self.mtm(), "timer");
        }

        #[unsafe(method(refreshWake:))]
        fn refresh_wake(&self, _sender: Option<&AnyObject>) {
            refresh(self.mtm(), "wake");
        }

        #[unsafe(method(refreshDay:))]
        fn refresh_day(&self, _sender: Option<&AnyObject>) {
            refresh(self.mtm(), "new day");
        }

        /// The watcher saw a change in the dex or the settings.
        #[unsafe(method(refreshFs:))]
        fn refresh_fs(&self, _sender: Option<&AnyObject>) {
            FS_PENDING.store(false, Ordering::SeqCst);
            refresh(self.mtm(), "files changed");
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

/// Ask Glyphdex to show the vault (Home) or one `note` in it, through a
/// `glyphdex://open` link: works whether or not the app is running.
fn open_link(note: Option<&str>) {
    let vault = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.vault.clone()));
    match vault {
        Some(v) => open_url(&glyphdex_core::open_url::link(&v.to_string_lossy(), note)),
        // No dex yet: Glyphdex opens on Settings to choose one.
        None => open_url(glyphdex_core::open_url::SETTINGS_LINK),
    }
}

fn open_url(url: &str) {
    let ok = Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        // No `glyphdex:` handler registered yet: launch the app by bundle id.
        eprintln!("glyphdex-menubar: {url} not handled; launching {APP_BUNDLE_ID}");
        if let Err(e) = Command::new("/usr/bin/open")
            .args(["-b", APP_BUNDLE_ID])
            .status()
        {
            eprintln!("glyphdex-menubar: cannot run open: {e}");
        }
    }
}

fn title(c: Counts, review: usize) -> Option<Retained<NSAttributedString>> {
    // Tasks: a checkbox, then today and overdue (red). Notes to review: a
    // pencil and the count. The icons tell the two apart.
    let mut s = String::new();
    let mut red: Option<(usize, usize)> = None;
    let len = |t: &str| t.encode_utf16().count();
    if c.today > 0 || c.overdue > 0 {
        s.push_str(" \u{2611} ");
        if c.today > 0 {
            s.push_str(&c.today.to_string());
        }
        if c.today > 0 && c.overdue > 0 {
            s.push_str(" \u{b7} ");
        }
        if c.overdue > 0 {
            let o = format!("{}!", c.overdue);
            red = Some((len(&s), len(&o)));
            s.push_str(&o);
        }
    }
    if review > 0 {
        s.push_str(if s.is_empty() { " " } else { "  " });
        s.push_str(&format!("\u{270e} {review}"));
    }
    if s.is_empty() {
        return None;
    }
    let m = NSMutableAttributedString::from_nsstring(&NSString::from_str(&s));
    if let Some((from, n)) = red {
        let range = NSRange::new(from, n);
        unsafe {
            m.addAttribute_value_range(
                NSForegroundColorAttributeName,
                &NSColor::systemRedColor(),
                range,
            );
        }
    }
    Some(Retained::into_super(m))
}

fn refresh(mtm: MainThreadMarker, reason: &str) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        let started = Instant::now();
        let today = Local::now().date_naive();
        if s.explicit.is_none() {
            s.vault =
                glyphdex_core::config::resolve_dex(None, &glyphdex_core::config::Config::load());
        }
        if s.watch.is_none() || s.watched != s.vault {
            // First run, or another dex was chosen: drop the old watchers.
            s.watch = Some(start_watch(&s.target, s.vault.as_deref()));
            s.watched = s.vault.clone();
        }
        let a = match &s.vault {
            None => Agenda::default(),
            Some(v) => match agenda(v, today) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("glyphdex-menubar: scan of {} failed: {e}", v.display());
                    Agenda::default()
                }
            },
        };
        eprintln!(
            "glyphdex-menubar: refresh ({reason}) {today} today={} overdue={} review={} scan={:?}",
            a.counts.today,
            a.counts.overdue,
            a.review,
            started.elapsed()
        );
        if let Some(b) = s.item.button(mtm) {
            match title(a.counts, a.review) {
                Some(t) => b.setAttributedTitle(&t),
                None => b.setTitle(ns_string!("")),
            }
        }
        if s.notice
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed().as_secs() >= NOTICE_SECS)
        {
            s.notice = None;
        }
        let notice = s.notice.as_ref().map(|(m, _)| m.as_str());
        let update = crate::updates::current();
        s.cards = build_menu(
            mtm,
            &s.menu,
            &s.target,
            &a,
            today,
            s.vault.is_some(),
            Extras {
                notice,
                update: update.as_deref(),
            },
        );
    });
}

fn attributed(parts: &[(&str, &NSFont, &NSColor)]) -> Retained<NSAttributedString> {
    let text: String = parts.iter().map(|p| p.0).collect();
    let m = NSMutableAttributedString::from_nsstring(&NSString::from_str(&text));
    let mut at = 0;
    for (t, font, color) in parts {
        let n = t.encode_utf16().count();
        let range = NSRange::new(at, n);
        unsafe {
            m.addAttribute_value_range(NSFontAttributeName, font, range);
            m.addAttribute_value_range(NSForegroundColorAttributeName, color, range);
        }
        at += n;
    }
    Retained::into_super(m)
}

fn clip(s: &str) -> String {
    if s.chars().count() <= MAX_TEXT {
        s.to_string()
    } else {
        let cut: String = s.chars().take(MAX_TEXT - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    }
}

/// The lines at the top of the menu besides the task cards.
struct Extras<'a> {
    /// A short message with a timeout.
    notice: Option<&'a str>,
    /// The update line (ADR 0017).
    update: Option<&'a str>,
}

/// Rebuild the dropdown: Open Glyphdex, an Overdue and a Today group of task
/// cards (two lines: the task, then its note and when), Quit.
/// Returns the cards in tag order.
fn build_menu(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    target: &Target,
    a: &Agenda,
    today: chrono::NaiveDate,
    has_dex: bool,
    extras: Extras<'_>,
) -> Vec<Card> {
    let Extras { notice, update } = extras;
    menu.removeAllItems();
    let mut cards = Vec::new();
    if let Some(msg) = notice {
        let n = menu_item(mtm, msg, None, target);
        n.setEnabled(false);
        menu.addItem(&n);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
    }
    let open = menu_item(mtm, "Open Glyphdex", Some(sel!(openApp:)), target);
    open.setKeyEquivalent(ns_string!("o"));
    menu.addItem(&open);
    // The app does the work; this line opens its update dialog, or About.
    if let Some(line) = update {
        menu.addItem(&menu_item(mtm, line, Some(sel!(openUpdates:)), target));
    }

    let header_font = NSFont::boldSystemFontOfSize(11.0);
    let title_font = NSFont::menuFontOfSize(13.0);
    let sub_font = NSFont::systemFontOfSize(11.0);
    let label = NSColor::labelColor();
    let grey = NSColor::secondaryLabelColor();
    let red = NSColor::systemRedColor();

    let groups: [(&str, &[Card], bool); 2] =
        [("OVERDUE", &a.overdue, true), ("TODAY", &a.today, false)];
    for (name, list, late) in groups {
        if list.is_empty() {
            continue;
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let header = menu_item(mtm, "", None, target);
        let count = format!("{name}  {}", list.len());
        header.setAttributedTitle(Some(&attributed(&[(
            &count,
            &header_font,
            if late { &red } else { &grey },
        )])));
        header.setEnabled(false);
        menu.addItem(&header);
        for c in list.iter().take(MAX_CARDS) {
            // Clicking the card opens its submenu: Mark as done, Open note.
            let mi = menu_item(mtm, "", None, target);
            let first = format!("{}{}\n", c.priority_mark(), clip(&c.description));
            let second = c.subtitle(today);
            mi.setAttributedTitle(Some(&attributed(&[
                (&first, &title_font, &label),
                (&second, &sub_font, if late { &red } else { &grey }),
            ])));
            mi.setToolTip(Some(&NSString::from_str(&format!(
                "{}\n{}",
                c.description, c.note
            ))));
            let sub = NSMenu::new(mtm);
            sub.setAutoenablesItems(false);
            for (name, action) in [
                ("Mark as done", sel!(completeCard:)),
                ("Open note", sel!(openCard:)),
            ] {
                let it = menu_item(mtm, name, Some(action), target);
                it.setTag(cards.len() as isize);
                sub.addItem(&it);
            }
            mi.setSubmenu(Some(&sub));
            mi.setTag(cards.len() as isize);
            cards.push(c.clone());
            menu.addItem(&mi);
        }
        if list.len() > MAX_CARDS {
            let more = menu_item(
                mtm,
                &format!("{} more on Home\u{2026}", list.len() - MAX_CARDS),
                Some(sel!(openApp:)),
                target,
            );
            menu.addItem(&more);
        }
    }
    if a.review > 0 {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let r = menu_item(
            mtm,
            &format!("Needs review  {}", a.review),
            Some(sel!(openReview:)),
            target,
        );
        menu.addItem(&r);
    }
    if !has_dex {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let none = menu_item(
            mtm,
            "Choose your dex in Glyphdex Settings\u{2026}",
            Some(sel!(openSettings:)),
            target,
        );
        menu.addItem(&none);
    } else if a.overdue.is_empty() && a.today.is_empty() && a.review == 0 {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let none = menu_item(mtm, "Nothing due today", None, target);
        none.setEnabled(false);
        menu.addItem(&none);
    }

    menu.addItem(&NSMenuItem::separatorItem(mtm));
    let settings = menu_item(
        mtm,
        "Glyphdex Settings\u{2026}",
        Some(sel!(openSettings:)),
        target,
    );
    settings.setKeyEquivalent(ns_string!(","));
    menu.addItem(&settings);
    let quit = menu_item(mtm, "Quit Glyphdex Menu", Some(sel!(quit:)), target);
    quit.setKeyEquivalent(ns_string!("q"));
    menu.addItem(&quit);
    cards
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<objc2::runtime::Sel>,
    target: &Target,
) -> Retained<NSMenuItem> {
    let mi = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            ns_string!(""),
        )
    };
    unsafe { mi.setTarget(Some(target)) };
    mi
}

pub fn run(explicit: Option<PathBuf>) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let target: Retained<Target> = unsafe { msg_send![Target::alloc(mtm), init] };

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        let data = NSData::with_bytes(ICON);
        if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
            img.setSize(NSSize::new(22.0, 22.0));
            img.setTemplate(true);
            button.setImage(Some(&img));
        }
    }
    // Clicking the icon shows the menu with the task cards (the standard
    // menu bar behaviour); "Open Glyphdex" is its first item.
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    item.setMenu(Some(&menu));

    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            vault: explicit.clone(),
            explicit,
            item,
            menu,
            target: target.clone(),
            cards: Vec::new(),
            notice: None,
            watch: None,
            watched: None,
        })
    });

    refresh(mtm, "start");

    // Safety net next to the file watcher: every 60 s, plus wake from sleep and calendar-day change (midnight).
    unsafe {
        let _ = NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            60.0,
            &target,
            sel!(refreshTimer:),
            None,
            true,
        );
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &target,
            sel!(refreshDay:),
            Some(ns_string!("NSCalendarDayChangedNotification")),
            None,
        );
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserver_selector_name_object(
                &target,
                sel!(refreshWake:),
                Some(ns_string!("NSWorkspaceDidWakeNotification")),
                None,
            );
    }

    app.run();
}
