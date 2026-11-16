//! AppKit glue: accessory app, NSStatusItem, NSMenu, refresh timer.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use chrono::Local;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSColor, NSEventMask, NSEventModifierFlags,
    NSEventType, NSForegroundColorAttributeName, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength, NSWorkspace,
};
use objc2_foundation::{
    NSAttributedString, NSData, NSMutableAttributedString, NSNotificationCenter, NSObject,
    NSObjectProtocol, NSRange, NSSize, NSString, NSTimer, ns_string,
};

use crate::counts::{Counts, count_vault};

/// Bundle id of the main app, see `scripts/bundle-macos.sh`.
const APP_BUNDLE_ID: &str = "dev.glyphdex.app";
const ICON: &[u8] = include_bytes!("../assets/menubarTemplate@2x.png");

struct State {
    vault: PathBuf,
    item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    today_mi: Retained<NSMenuItem>,
    overdue_mi: Retained<NSMenuItem>,
}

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
        /// Status button: left click opens the app, right/ctrl click shows the menu.
        #[unsafe(method(clicked:))]
        fn clicked(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            let app = NSApplication::sharedApplication(mtm);
            let right = app.currentEvent().is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp
                    || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if right {
                STATE.with(|s| {
                    if let Some(s) = s.borrow().as_ref() {
                        s.item.setMenu(Some(&s.menu));
                        if let Some(b) = s.item.button(mtm) {
                            unsafe { b.performClick(None) };
                        }
                        s.item.setMenu(None);
                    }
                });
            } else {
                open_app();
            }
        }

        #[unsafe(method(openApp:))]
        fn open_app_action(&self, _sender: Option<&AnyObject>) {
            open_app();
        }

        #[unsafe(method(refresh:))]
        fn refresh_action(&self, _sender: Option<&AnyObject>) {
            refresh(self.mtm());
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

fn open_app() {
    let vault = STATE.with(|s| s.borrow().as_ref().map(|s| s.vault.clone()));
    let Some(vault) = vault else { return };
    // `--args` only reaches a fresh launch; an already running app is just activated.
    if let Err(e) = Command::new("/usr/bin/open")
        .args(["-b", APP_BUNDLE_ID, "--args"])
        .arg(&vault)
        .status()
    {
        eprintln!("glyphdex-menubar: cannot run open: {e}");
    }
}

fn title(c: Counts) -> Option<Retained<NSAttributedString>> {
    let (s, red_from) = match (c.today, c.overdue) {
        (0, 0) => return None,
        (t, 0) => (format!(" {t}"), None),
        (0, o) => (format!(" {o}!"), Some(1)),
        (t, o) => {
            let a = format!(" {t} · ");
            let n = a.encode_utf16().count();
            (format!("{a}{o}!"), Some(n))
        }
    };
    let total = s.encode_utf16().count();
    let m = NSMutableAttributedString::from_nsstring(&NSString::from_str(&s));
    if let Some(from) = red_from {
        let range = NSRange::new(from, total - from);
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

fn refresh(mtm: MainThreadMarker) {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(s) = s.as_ref() else { return };
        let started = Instant::now();
        let today = Local::now().date_naive();
        let c = match count_vault(&s.vault, today) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("glyphdex-menubar: scan failed: {e}");
                return;
            }
        };
        eprintln!(
            "glyphdex-menubar: {today} today={} overdue={} scan={:?}",
            c.today,
            c.overdue,
            started.elapsed()
        );
        s.today_mi
            .setTitle(&NSString::from_str(&format!("Today: {}", c.today)));
        s.overdue_mi
            .setTitle(&NSString::from_str(&format!("Overdue: {}", c.overdue)));
        if let Some(b) = s.item.button(mtm) {
            match title(c) {
                Some(t) => b.setAttributedTitle(&t),
                None => b.setTitle(ns_string!("")),
            }
        }
    });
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

pub fn run(vault: PathBuf) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let target: Retained<Target> = unsafe { msg_send![Target::alloc(mtm), init] };

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        let data = NSData::with_bytes(ICON);
        if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
            img.setSize(NSSize::new(18.0, 18.0));
            img.setTemplate(true);
            button.setImage(Some(&img));
        }
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(clicked:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
    }

    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let open = menu_item(mtm, "Open Glyphdex", Some(sel!(openApp:)), &target);
    let today_mi = menu_item(mtm, "Today: 0", None, &target);
    let overdue_mi = menu_item(mtm, "Overdue: 0", None, &target);
    today_mi.setEnabled(false);
    overdue_mi.setEnabled(false);
    let refresh_mi = menu_item(mtm, "Refresh", Some(sel!(refresh:)), &target);
    let quit = menu_item(mtm, "Quit", Some(sel!(quit:)), &target);
    menu.addItem(&open);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&today_mi);
    menu.addItem(&overdue_mi);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&refresh_mi);
    menu.addItem(&quit);

    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            vault,
            item,
            menu,
            today_mi,
            overdue_mi,
        })
    });

    refresh(mtm);

    // Every 60 s, plus wake from sleep and calendar-day change (midnight).
    unsafe {
        let _ = NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            60.0,
            &target,
            sel!(refresh:),
            None,
            true,
        );
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &target,
            sel!(refresh:),
            Some(ns_string!("NSCalendarDayChangedNotification")),
            None,
        );
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserver_selector_name_object(
                &target,
                sel!(refresh:),
                Some(ns_string!("NSWorkspaceDidWakeNotification")),
                None,
            );
    }

    app.run();
}
