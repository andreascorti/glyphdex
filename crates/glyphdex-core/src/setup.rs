//! First-run setup wizard and guided tour: the pure state, no UI.
//!
//! Standard flow is three steps (Welcome, Dex, Appearance). After the third
//! the user finishes or takes the optional advanced steps (AI provider, MCP
//! server, menu bar helper), each skippable. Whether the wizard was completed
//! is the `setup_done` flag of [`crate::config::Config`].

/// A wizard screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Dex,
    Appearance,
    Ai,
    Mcp,
    MenuBar,
}

impl Step {
    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Welcome",
            Step::Dex => "Your dex",
            Step::Appearance => "Appearance",
            Step::Ai => "AI writing",
            Step::Mcp => "MCP server",
            Step::MenuBar => "Menu bar helper",
        }
    }

    /// 1-based position in the whole flow.
    pub fn number(self) -> usize {
        self as usize + 1
    }

    /// An optional step of the advanced setup.
    pub fn is_advanced(self) -> bool {
        self.number() > STANDARD_STEPS
    }
}

/// Steps of the standard flow.
pub const STANDARD_STEPS: usize = 3;
/// Steps of the flow with the advanced setup.
pub const ALL_STEPS: usize = 6;

/// What a click on the primary button of a step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advance {
    /// Moved to another step.
    Moved,
    /// Not allowed yet (the dex step needs a dex).
    Blocked,
    /// The last step of the flow was passed.
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wizard {
    step: Step,
    /// The dex was created by this wizard (a new empty folder or an Obsidian
    /// import), so Finish may add the welcome note to it. Never true for a
    /// folder the user already had.
    fresh_dex: bool,
}

impl Default for Wizard {
    fn default() -> Self {
        Self::new()
    }
}

impl Wizard {
    pub fn new() -> Self {
        Wizard {
            step: Step::Welcome,
            fresh_dex: false,
        }
    }

    pub fn fresh_dex(&self) -> bool {
        self.fresh_dex
    }

    pub fn set_fresh_dex(&mut self, fresh: bool) {
        self.fresh_dex = fresh;
    }

    pub fn step(&self) -> Step {
        self.step
    }

    /// Steps in the flow the user is in now: 3, or 6 once in the advanced part.
    pub fn total(&self) -> usize {
        if self.step.is_advanced() {
            ALL_STEPS
        } else {
            STANDARD_STEPS
        }
    }

    /// The standard flow ends here: Finish, Take a tour or Advanced setup.
    pub fn at_choice(&self) -> bool {
        self.step == Step::Appearance
    }

    /// Next step. The dex step needs a dex; the Appearance step has no next
    /// (see [`Self::at_choice`], [`Self::start_advanced`]); the last advanced
    /// step finishes.
    pub fn next(&mut self, has_dex: bool) -> Advance {
        let to = match self.step {
            Step::Welcome => Step::Dex,
            Step::Dex if !has_dex => return Advance::Blocked,
            Step::Dex => Step::Appearance,
            Step::Appearance => return Advance::Blocked,
            Step::Ai => Step::Mcp,
            Step::Mcp => Step::MenuBar,
            Step::MenuBar => return Advance::Finished,
        };
        self.step = to;
        Advance::Moved
    }

    /// From the choice screen into the optional steps.
    pub fn start_advanced(&mut self) {
        if self.at_choice() {
            self.step = Step::Ai;
        }
    }

    pub fn can_back(&self) -> bool {
        self.step != Step::Welcome
    }

    /// Previous step; the first advanced step goes back to the choice screen.
    pub fn back(&mut self) {
        self.step = match self.step {
            Step::Welcome | Step::Dex => Step::Welcome,
            Step::Appearance => Step::Dex,
            Step::Ai => Step::Appearance,
            Step::Mcp => Step::Ai,
            Step::MenuBar => Step::Mcp,
        };
    }
}

/// Show the wizard at launch: a first run, with no dex and no finished setup.
/// A dex in the config counts even when its folder cannot be opened now (an
/// unplugged drive): that user is not new.
pub fn show_at_launch(has_dex: bool, config_has_dex: bool, setup_done: bool) -> bool {
    !has_dex && !config_has_dex && !setup_done
}

/// An existing user (a dex in the config) gets `setup_done` set at launch.
pub fn mark_existing_user(config_has_dex: bool, setup_done: bool) -> bool {
    config_has_dex && !setup_done
}

/// Where a tour step takes the app, when there is a dex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Stay,
    Home,
    Graph,
    Weekly,
    /// The example note, in Preview.
    ExamplePreview,
    /// The example note, edited in the Live flavour.
    ExampleLive,
    /// The example note, edited in the Source flavour.
    ExampleSource,
    /// The example note, in Preview, with its drawing.
    ExampleDrawing,
}

impl Go {
    /// The step shows the example note, which exists only in memory for the
    /// tour (never in the dex).
    pub fn needs_example(self) -> bool {
        matches!(
            self,
            Go::ExamplePreview | Go::ExampleLive | Go::ExampleSource | Go::ExampleDrawing
        )
    }
}

/// The part of the window a tour step points at (drawn with an outline).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Sidebar,
    Search,
    RailGraph,
    HomeTasks,
    RailWeekly,
    /// The Preview / Edit button of the note header.
    ModeToggle,
    /// The Source / Live switch shown while editing.
    ModeSwitch,
    /// The Drawing button of the note header.
    InsertDrawing,
    /// The formatting toolbar under the tabs.
    FormatToolbar,
}

impl Target {
    pub fn id(self) -> &'static str {
        match self {
            Target::Sidebar => "sidebar",
            Target::Search => "search",
            Target::RailGraph => "rail-graph",
            Target::HomeTasks => "home-tasks",
            Target::RailWeekly => "rail-weekly",
            Target::ModeToggle => "mode-toggle",
            Target::ModeSwitch => "mode-switch",
            Target::InsertDrawing => "insert-drawing",
            Target::FormatToolbar => "format-toolbar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TourStep {
    pub title: &'static str,
    pub body: &'static str,
    pub go: Go,
    pub target: Target,
}

// Find and replace (Cmd+F) is not on this list until it is on main.
pub const TOUR: [TourStep; 10] = [
    TourStep {
        title: "Sidebar and tree",
        body: "Your notes and folders live in the sidebar tree on the left. Order them by name, by date or by hand. Cmd+\\ hides the sidebar.",
        go: Go::Stay,
        target: Target::Sidebar,
    },
    TourStep {
        title: "Search and go to anything",
        body: "Cmd+K finds notes by title, text inside notes, and commands. Cmd+click opens a note in a new tab. A note is open in one tab only.",
        go: Go::Stay,
        target: Target::Search,
    },
    TourStep {
        title: "Graph",
        body: "Your links between notes drawn as a graph. Orphans are notes nothing links to. Ghosts are links to notes that do not exist yet.",
        go: Go::Graph,
        target: Target::RailGraph,
    },
    TourStep {
        title: "Home and tasks",
        body: "Home gathers the tasks you write in any note, by due date: overdue, today, this week, later. Tick them here or in the note.",
        go: Go::Home,
        target: Target::HomeTasks,
    },
    TourStep {
        title: "Weekly update",
        body: "The tasks you finished and plan, and the notes you worked on this week. If you turned on AI writing, it can write a short update for you to send.",
        go: Go::Weekly,
        target: Target::RailWeekly,
    },
    TourStep {
        title: "Preview",
        body: "This example note exists only for the tour. Preview shows a note as it reads: headings, lists, tasks, links and code. Cmd+E switches to editing.",
        go: Go::ExamplePreview,
        target: Target::ModeToggle,
    },
    TourStep {
        title: "Edit, Live",
        body: "Edit with Live shows the formatting while you type, and the markdown signs only on the line you are on. Try typing: nothing here is saved.",
        go: Go::ExampleLive,
        target: Target::ModeSwitch,
    },
    TourStep {
        title: "Formatting toolbar",
        body: "The toolbar formats without any Markdown: headings, bold, lists, links, tables and more. Select some text to get the main buttons next to it. You can turn the toolbar off in Settings.",
        go: Go::ExampleLive,
        target: Target::FormatToolbar,
    },
    TourStep {
        title: "Edit, Source",
        body: "Source is the plain Markdown text of the same note. Your notes stay ordinary .md files that any other app can open.",
        go: Go::ExampleSource,
        target: Target::ModeSwitch,
    },
    TourStep {
        title: "Drawings",
        body: "The Drawing button, or Shift+Cmd+D, adds a drawing inside the note. Draw boxes and arrows on a canvas. The drawing is stored in the note file.",
        go: Go::ExampleDrawing,
        target: Target::InsertDrawing,
    },
];

/// The tour in progress.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tour {
    index: usize,
    from_wizard: bool,
}

impl Tour {
    pub fn new() -> Self {
        Tour::default()
    }

    /// A tour offered on the wizard's last screen: when it ends the wizard
    /// comes back, and only Finish or Skip there completes the setup.
    pub fn from_wizard() -> Self {
        Tour {
            index: 0,
            from_wizard: true,
        }
    }

    pub fn returns_to_wizard(&self) -> bool {
        self.from_wizard
    }

    pub fn step(&self) -> &'static TourStep {
        &TOUR[self.index]
    }

    /// 1-based, and the total, for "2 of 6".
    pub fn position(&self) -> (usize, usize) {
        (self.index + 1, TOUR.len())
    }

    pub fn is_last(&self) -> bool {
        self.index + 1 == TOUR.len()
    }

    pub fn can_back(&self) -> bool {
        self.index > 0
    }

    /// Next step; `false` after the last one (the tour is over).
    pub fn advance(&mut self) -> bool {
        if self.is_last() {
            return false;
        }
        self.index += 1;
        true
    }

    pub fn back(&mut self) {
        self.index = self.index.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_flow_is_three_steps_then_a_choice() {
        let mut w = Wizard::new();
        assert_eq!((w.step().number(), w.total()), (1, 3));
        assert_eq!(w.next(false), Advance::Moved);
        assert_eq!(w.step(), Step::Dex);
        assert_eq!(w.next(true), Advance::Moved);
        assert_eq!(w.step(), Step::Appearance);
        assert!(w.at_choice());
        assert_eq!(w.next(true), Advance::Blocked, "finish or go advanced");
    }

    #[test]
    fn the_dex_step_needs_a_dex() {
        let mut w = Wizard::new();
        w.next(false);
        assert_eq!(w.next(false), Advance::Blocked);
        assert_eq!(w.step(), Step::Dex);
    }

    #[test]
    fn advanced_steps_are_skipped_in_order_and_the_last_finishes() {
        let mut w = Wizard::new();
        w.next(true);
        w.next(true);
        w.start_advanced();
        assert_eq!((w.step(), w.total()), (Step::Ai, 6));
        assert_eq!(w.next(true), Advance::Moved);
        assert_eq!(w.step(), Step::Mcp);
        assert_eq!(w.next(true), Advance::Moved);
        assert_eq!(w.step(), Step::MenuBar);
        assert_eq!(w.next(true), Advance::Finished);
    }

    #[test]
    fn start_advanced_only_from_the_choice() {
        let mut w = Wizard::new();
        w.start_advanced();
        assert_eq!(w.step(), Step::Welcome);
    }

    #[test]
    fn back_walks_the_flow_and_stops_at_welcome() {
        let mut w = Wizard::new();
        assert!(!w.can_back());
        w.next(true);
        w.next(true);
        w.start_advanced();
        for want in [Step::Appearance, Step::Dex, Step::Welcome, Step::Welcome] {
            w.back();
            assert_eq!(w.step(), want);
        }
    }

    #[test]
    fn the_wizard_shows_only_on_a_first_run() {
        assert!(show_at_launch(false, false, false));
        assert!(
            !show_at_launch(true, false, false),
            "a dex means not a first run"
        );
        assert!(
            !show_at_launch(false, false, true),
            "setup was finished or skipped"
        );
        assert!(
            !show_at_launch(false, true, false),
            "a configured dex that cannot be opened is not a first run"
        );
    }

    #[test]
    fn existing_users_get_the_flag() {
        assert!(mark_existing_user(true, false));
        assert!(!mark_existing_user(true, true));
        assert!(
            !mark_existing_user(false, false),
            "a new user must see the wizard"
        );
    }

    #[test]
    fn only_a_dex_the_wizard_made_is_fresh() {
        let mut w = Wizard::new();
        assert!(!w.fresh_dex());
        w.set_fresh_dex(true);
        assert!(w.fresh_dex());
        w.set_fresh_dex(false);
        assert!(!w.fresh_dex());
    }

    #[test]
    fn a_tour_from_the_wizard_returns_to_it_and_a_later_one_does_not() {
        assert!(Tour::from_wizard().returns_to_wizard());
        assert!(!Tour::new().returns_to_wizard());
        let mut t = Tour::from_wizard();
        t.advance();
        t.back();
        assert!(
            t.returns_to_wizard(),
            "moving does not change where it ends"
        );
    }

    #[test]
    fn every_tour_step_has_a_unique_target_id() {
        let ids: Vec<_> = TOUR.iter().map(|s| s.target.id()).collect();
        assert!(ids.iter().all(|i| !i.is_empty()));
        let mut u = ids.clone();
        u.sort();
        u.dedup();
        // Nine elements for ten steps: Live and Source share the switch.
        assert_eq!(u.len(), ids.len() - 1);
    }

    #[test]
    fn mode_steps_share_one_target_id_only_where_they_share_the_element() {
        // Live and Source point at the same switch, so ids may repeat there.
        let live = TOUR.iter().find(|s| s.go == Go::ExampleLive).unwrap();
        let src = TOUR.iter().find(|s| s.go == Go::ExampleSource).unwrap();
        assert_eq!(live.target, src.target);
    }

    #[test]
    fn exactly_the_edit_mode_and_drawing_steps_need_the_example_note() {
        let needing: Vec<_> = TOUR
            .iter()
            .filter(|s| s.go.needs_example())
            .map(|s| s.title)
            .collect();
        assert_eq!(
            needing,
            [
                "Preview",
                "Edit, Live",
                "Formatting toolbar",
                "Edit, Source",
                "Drawings"
            ]
        );
        assert!(!Go::Home.needs_example() && !Go::Stay.needs_example());
        // The example steps come last, so the tour leaves it once, at the end.
        let first = TOUR.iter().position(|s| s.go.needs_example()).unwrap();
        assert!(TOUR[first..].iter().all(|s| s.go.needs_example()));
    }

    #[test]
    fn the_tour_walks_forward_and_back_and_ends() {
        let mut t = Tour::new();
        assert!(!t.can_back());
        assert_eq!(t.position(), (1, TOUR.len()));
        while !t.is_last() {
            assert!(t.advance());
        }
        assert_eq!(t.position().0, TOUR.len());
        assert!(!t.advance(), "past the last step the tour is over");
        t.back();
        assert_eq!(t.position().0, TOUR.len() - 1);
    }

    #[test]
    fn every_tour_step_has_text() {
        for s in &TOUR {
            assert!(!s.title.is_empty() && !s.body.is_empty());
        }
    }
}
