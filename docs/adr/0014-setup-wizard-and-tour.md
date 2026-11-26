# ADR 0014: First-run setup wizard and guided tour

Status: accepted

## Context

With no dex chosen, the app opened on Settings, and creating notes only said "Choose your dex in Settings". A new user got no explanation and no path to the optional features (AI writing, MCP server, menu bar helper).

## Decision

- **Wizard on a first run only.** It opens at launch when there is no dex (not even one in the config whose folder cannot be opened now) and `setup_done` is not set. A user with a dex in the config gets `setup_done` set at launch in `config.json`. A user who already has a dex never sees it unasked. "Skip setup" also sets the flag; with no dex the app then opens on Home as before.
- **Standard flow, three steps:** Welcome, Dex (create a new folder, use an existing folder, or import an Obsidian vault with the existing import), Appearance (System, Light, Dark). The Dex step cannot be left without a dex. After step 3: Finish, Take a tour, or Advanced setup.
- **Advanced setup, three optional steps,** each skippable: AI provider for the weekly update, MCP server, menu bar helper. They reuse the Settings sections and config keys, so nothing new is stored. The AI step states the security model of [ADR 0013](0013-ai-writing-with-local-cli-tools.md): no tools, no MCP or project config, no shell, no kept history, user-triggered runs only, blocked folders never sent. It adds that Codex, when installed, runs in a read-only sandbox, a weaker guarantee. The menu bar helper has no setting (it starts with the app), so its step explains it and can start it now.
- **Finish** writes `Welcome to Glyphdex.md` (the demo note) and opens it only in a dex the wizard just created (a new empty folder or an Obsidian import), and never over a note of that name. A folder the user already had, and a re-run, are not changed: Finish goes to Home.
- **Run again** from Settings ("Run setup again"), the Help menu and the palette. The only new stored value is `setup_done`.
- **Guided tour:** nine cards: sidebar tree, search, graph, Home and tasks, weekly update, then Preview, Edit with Live, Edit with Source and drawings. It is shown over the app, moves it to the page each card describes and outlines the part of the window the card is about (sidebar, search box, graph and weekly icons, the Home task list, the Preview / Edit button, the Source / Live switch, the Drawing button). Offered on the last wizard screen, and started from the Help menu, Settings and the palette. Esc closes it; the arrow keys move unless a text field has the focus. When it ends, by any route, the user is put back where they were: the note, view and editing mode they had, or the wizard's last screen when the tour started there (only Finish or Skip completes the setup). While the wizard is open the menu entry says to finish first. Find and replace joins the list when it is on main, and the mode names follow the view rename when that is on main.
- **The example note** for the four mode and drawing cards (a new dex has no note to show) is in memory only: a note session with no path, like the demo note shown when there is no dex. It is never written, indexed, searched or listed, so nothing of it can stay in a dex, and quitting mid-tour leaves nothing to clean. Switching the editing flavour for the cards does not write `config.json`; the user's setting is put back at the end.
- **Pure logic** (step machine, `show_at_launch`, tour list and position) is `glyphdex_core::setup`, unit tested. `workspace/setup_view.rs` only draws it and calls the Settings code.
