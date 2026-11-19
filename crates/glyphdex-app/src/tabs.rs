//! Tabs of open notes. Each tab keeps its own back/forward history, so the
//! user can browse a trail of notes inside one tab and keep other notes open
//! beside it. Pure logic over vault paths (no UI types), so it is unit tested.
//!
//! Only paths are stored. The workspace shows the current note of the active
//! tab through its single editor: switching a tab saves, then reloads.

/// Longest back history kept per tab.
const MAX_HISTORY: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tab {
    history: Vec<String>,
    pos: usize,
}

impl Tab {
    fn current(&self) -> &str {
        &self.history[self.pos]
    }
}

#[derive(Debug, Default, Clone)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
}

impl Tabs {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    /// The note the active tab shows.
    #[cfg(test)]
    pub fn current(&self) -> Option<&str> {
        self.tabs.get(self.active).map(Tab::current)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.tabs.iter().map(Tab::current)
    }

    pub fn can_back(&self) -> bool {
        self.tabs.get(self.active).is_some_and(|t| t.pos > 0)
    }

    pub fn can_forward(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| t.pos + 1 < t.history.len())
    }

    /// The tab whose current note is `rel`.
    fn find(&self, rel: &str) -> Option<usize> {
        self.tabs.iter().position(|t| t.current() == rel)
    }

    /// Navigate the active tab to `rel` (a link, the tree, search): it becomes
    /// the tab's current note and the forward trail is dropped. The first visit
    /// creates the first tab. Visiting the note already shown changes nothing.
    /// A note is open in one tab only: when another tab shows `rel`, that tab
    /// is focused instead and the active tab's trail is left alone.
    pub fn visit(&mut self, rel: &str) {
        if let Some(i) = self.find(rel) {
            self.active = i;
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            self.open_new(rel);
            return;
        };
        if tab.current() == rel {
            return;
        }
        tab.history.truncate(tab.pos + 1);
        tab.history.push(rel.to_string());
        if tab.history.len() > MAX_HISTORY {
            tab.history.remove(0);
        }
        tab.pos = tab.history.len() - 1;
    }

    /// Open `rel` in a new tab beside the active one, and make it active. A
    /// note already open in a tab is focused there instead (one tab per note).
    pub fn open_new(&mut self, rel: &str) {
        if let Some(i) = self.find(rel) {
            self.active = i;
            return;
        }
        let at = if self.tabs.is_empty() {
            0
        } else {
            self.active + 1
        };
        self.tabs.insert(
            at,
            Tab {
                history: vec![rel.to_string()],
                pos: 0,
            },
        );
        self.active = at;
    }

    /// Make tab `i` active; its note, when `i` is valid.
    pub fn switch(&mut self, i: usize) -> Option<String> {
        if i >= self.tabs.len() {
            return None;
        }
        self.active = i;
        Some(self.tabs[i].current().to_string())
    }

    /// The next (`step` 1) or previous (`step` -1) tab, wrapping around.
    pub fn cycle(&mut self, step: isize) -> Option<String> {
        let n = self.tabs.len();
        if n < 2 {
            return None;
        }
        let i = (self.active as isize + step).rem_euclid(n as isize) as usize;
        self.switch(i)
    }

    /// Close tab `i`. Returns the note to show when the active tab changed
    /// (a neighbour takes over), `None` when nothing else needs showing.
    pub fn close(&mut self, i: usize) -> Option<String> {
        if i >= self.tabs.len() {
            return None;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.active = 0;
            return None;
        }
        if i < self.active {
            self.active -= 1;
            return None;
        }
        if i == self.active {
            self.active = self.active.min(self.tabs.len() - 1);
            return Some(self.tabs[self.active].current().to_string());
        }
        None
    }

    /// One step back in the active tab; the note to show.
    pub fn back(&mut self) -> Option<String> {
        let tab = self.tabs.get_mut(self.active)?;
        if tab.pos == 0 {
            return None;
        }
        tab.pos -= 1;
        Some(tab.current().to_string())
    }

    /// One step forward in the active tab; the note to show.
    pub fn forward(&mut self) -> Option<String> {
        let tab = self.tabs.get_mut(self.active)?;
        if tab.pos + 1 >= tab.history.len() {
            return None;
        }
        tab.pos += 1;
        Some(tab.current().to_string())
    }

    /// A note or folder moved from `old` to `new`: follow it in every history.
    pub fn remap(&mut self, old: &str, new: &str) {
        let under = format!("{old}/");
        for tab in &mut self.tabs {
            for p in &mut tab.history {
                if p == old {
                    *p = new.to_string();
                } else if let Some(rest) = p.strip_prefix(&under) {
                    *p = format!("{new}/{rest}");
                }
            }
        }
    }

    /// Drop every history entry whose note no longer exists, and any tab left
    /// empty. Repeated neighbours collapse into one.
    pub fn prune(&mut self, exists: impl Fn(&str) -> bool) {
        let old_active = self.active;
        let mut active = 0;
        let mut kept: Vec<Tab> = Vec::new();
        for (i, tab) in self.tabs.drain(..).enumerate() {
            let mut history: Vec<String> = Vec::new();
            let mut pos = 0;
            for (j, p) in tab.history.iter().enumerate() {
                if !exists(p) || history.last() == Some(p) {
                    // A dropped or repeated entry: the cursor stays on the
                    // entry before it (or the next one at the very start).
                    if j == tab.pos && !history.is_empty() {
                        pos = history.len() - 1;
                    }
                    continue;
                }
                history.push(p.clone());
                if j <= tab.pos {
                    pos = history.len() - 1;
                }
            }
            if history.is_empty() {
                continue;
            }
            if i == old_active {
                active = kept.len();
            } else if i < old_active {
                active = kept.len() + 1;
            }
            kept.push(Tab { history, pos });
        }
        self.active = active.min(kept.len().saturating_sub(1));
        self.tabs = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(first: &str) -> Tabs {
        let mut t = Tabs::default();
        t.visit(first);
        t
    }

    #[test]
    fn the_first_visit_makes_the_first_tab() {
        let t = tabs("a.md");
        assert_eq!((t.len(), t.current()), (1, Some("a.md")));
        assert!(!t.can_back() && !t.can_forward());
    }

    #[test]
    fn visits_build_a_trail_that_back_and_forward_walk() {
        let mut t = tabs("a.md");
        t.visit("b.md");
        t.visit("c.md");
        assert_eq!(t.len(), 1, "navigating stays in the same tab");
        assert_eq!(t.back().as_deref(), Some("b.md"));
        assert_eq!(t.back().as_deref(), Some("a.md"));
        assert_eq!(t.back(), None, "at the start");
        assert_eq!(t.forward().as_deref(), Some("b.md"));
        assert!(t.can_forward());
    }

    #[test]
    fn a_new_visit_drops_the_forward_trail() {
        let mut t = tabs("a.md");
        t.visit("b.md");
        t.back();
        t.visit("c.md");
        assert!(!t.can_forward());
        assert_eq!(t.back().as_deref(), Some("a.md"));
    }

    #[test]
    fn visiting_the_current_note_changes_nothing() {
        let mut t = tabs("a.md");
        t.visit("a.md");
        assert!(!t.can_back());
    }

    #[test]
    fn a_note_is_open_in_one_tab_only() {
        let mut t = tabs("a.md");
        t.open_new("b.md"); // a b, active b
        t.visit("a.md"); // focuses the tab of a
        assert_eq!((t.len(), t.active(), t.current()), (2, 0, Some("a.md")));
        assert!(!t.can_back(), "the trail of the tab we left is untouched");
        t.open_new("b.md"); // focuses too, no duplicate
        assert_eq!((t.len(), t.active(), t.current()), (2, 1, Some("b.md")));
        assert!(!t.can_back());
    }

    #[test]
    fn tabs_keep_separate_histories() {
        let mut t = tabs("a.md");
        t.visit("b.md");
        t.open_new("x.md");
        t.visit("y.md");
        assert_eq!((t.len(), t.active()), (2, 1));
        assert_eq!(t.back().as_deref(), Some("x.md"));
        assert_eq!(t.switch(0).as_deref(), Some("b.md"));
        assert_eq!(t.back().as_deref(), Some("a.md"));
        assert_eq!(t.paths().collect::<Vec<_>>(), ["a.md", "x.md"]);
    }

    #[test]
    fn a_new_tab_opens_beside_the_active_one() {
        let mut t = tabs("a.md");
        t.open_new("b.md");
        t.switch(0);
        t.open_new("c.md");
        assert_eq!(t.paths().collect::<Vec<_>>(), ["a.md", "c.md", "b.md"]);
        assert_eq!(t.active(), 1);
    }

    #[test]
    fn closing_picks_a_neighbour_and_keeps_the_active_tab_stable() {
        let mut t = tabs("a.md");
        t.open_new("b.md");
        t.open_new("c.md"); // a b c, active c
        assert_eq!(t.close(0), None, "closing before the active tab");
        assert_eq!((t.active(), t.current()), (1, Some("c.md")));
        assert_eq!(t.close(1).as_deref(), Some("b.md"), "the active tab closes");
        assert_eq!(t.close(0), None);
        assert!(t.is_empty());
        assert_eq!(t.close(0), None);
    }

    #[test]
    fn cycling_wraps() {
        let mut t = tabs("a.md");
        t.open_new("b.md");
        assert_eq!(t.cycle(1).as_deref(), Some("a.md"));
        assert_eq!(t.cycle(-1).as_deref(), Some("b.md"));
        assert_eq!(tabs("a.md").cycle(1), None, "one tab has nowhere to go");
    }

    #[test]
    fn moves_are_followed_for_notes_and_folders() {
        let mut t = tabs("Area/a.md");
        t.visit("Area/Sub/b.md");
        t.visit("Areas/c.md");
        t.remap("Area", "Zone");
        t.back();
        assert_eq!(t.current(), Some("Zone/Sub/b.md"));
        t.back();
        assert_eq!(t.current(), Some("Zone/a.md"));
        t.remap("Zone/a.md", "Zone/z.md");
        assert_eq!(t.current(), Some("Zone/z.md"));
        t.forward();
        t.forward();
        assert_eq!(
            t.current(),
            Some("Areas/c.md"),
            "a name prefix is not a folder"
        );
    }

    #[test]
    fn deleted_notes_leave_the_trail_and_empty_tabs_close() {
        let mut t = tabs("a.md");
        t.visit("b.md");
        t.visit("c.md");
        t.open_new("gone.md");
        t.switch(0);
        t.back(); // on b
        t.prune(|p| p != "b.md" && p != "gone.md");
        assert_eq!(t.len(), 1, "the tab of a deleted note is gone");
        assert_eq!(t.current(), Some("a.md"));
        assert!(!t.can_back());
        assert!(t.can_forward());
        assert_eq!(t.forward().as_deref(), Some("c.md"));
    }

    #[test]
    fn pruning_keeps_the_same_tab_active() {
        let mut t = tabs("gone.md");
        t.open_new("b.md");
        t.open_new("c.md");
        t.prune(|p| p != "gone.md");
        assert_eq!((t.len(), t.current()), (2, Some("c.md")));
        assert_eq!(t.active(), 1);
    }

    #[test]
    fn history_is_capped() {
        let mut t = tabs("n0.md");
        for i in 1..=MAX_HISTORY + 20 {
            t.visit(&format!("n{i}.md"));
        }
        let mut steps = 0;
        while t.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, MAX_HISTORY - 1);
    }
}
