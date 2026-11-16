# GPUI viability spike

Date: 2026-11-13. Run on the user's Mac (arm64, Rust 1.96, Xcode 21 / Apple clang 21, Metal available). Goal: does Rust + GPUI build and render here, and how much of the text editor does GPUI hand over.

## Headline result

GPUI builds and compiles cleanly on this machine. Both the published `gpui-standalone` fork and the canonical Zed `gpui` (git dependency) compiled their full dependency trees, including the macOS Metal platform and shaders, with zero toolchain or linker errors. The only failures were in the spike's own entrypoint code, not in GPUI itself. The toolchain is viable.

## What was tested

A minimal app: one window rendering a styled rounded rectangle labelled "Gateway" plus a text line, using GPUI's `div()` + flex styling API (the same primitives the editor shell and the drawer would use). The styling/layout API (`flex`, `gap`, `bg`, `rounded`, `text_color`, `child`) is ergonomic and Tailwind-like, and it compiled fine. Rendering the rectangle + text is clearly well within GPUI's wheelhouse.

## The real finding: distribution and API churn, not capability

GPUI is capable but its packaging is unstable, which is a project risk to plan around:

1. **No clean published crate.** The canonical way to use GPUI is a git dependency on the Zed monorepo (a moving target, pinned by commit). The crates.io presence is a stale 0.2.x plus several third-party snapshot forks (`gpui-standalone`, `gpui-unofficial`, `gpui-pre`, `gpui-fast`, `open-gpui`, `gpui_kit`). Public reports indicate the maintainers paused community-facing GPUI work in early 2026 to focus on Zed.
2. **The convenience entrypoint is not in the public surface.** Examples across every variant call `application()` (or `gpui_platform::application()`), but that helper is NOT part of what a downstream crate can call: in `gpui-standalone` it lives in an unpublished companion crate; in current Zed `gpui` it was refactored out, leaving only `Application::with_platform(platform)` and `new_inaccessible(platform)` public. The widely documented `Application::new()` has been removed from current main. So "hello window" is not copy-paste from the README; the entrypoint must be derived per snapshot.
3. **Heavy build.** The git-dep build pulls the Zed checkout (~0.5 GB) and produces a ~2.6 GB target dir for a hello-world. First build is long. Normal for this class, but it sets the iteration cost.

## Implications for glyphdex

- **Pin a specific GPUI source.** Either a pinned Zed commit (git dep) or a specific snapshot fork version. Treat GPUI upgrades as deliberate, tested events, not `cargo update`. Record the pin in the repo.
- **Wrap the entrypoint once.** Write a thin `glyphdex-shell` that owns window/platform construction against the chosen pin, so the rest of the app never touches the churning `Application` surface. If the pin's API moves, only this wrapper changes.
- **Budget for a long first build and a large target dir** in any CI or fresh-clone flow.
- **Capability risk is low; maintenance risk is real.** The pixels are not the problem. The problem is depending on an unstable, Zed-internal-first library with sparse downstream support. This is the accepted tax for native quality (ADR 0001), now evidenced rather than assumed.

## Text editor primitive (ADR 0007): still open, now better scoped

The spike did not yet build a text input, but the relevant examples exist in the Zed checkout (`text.rs`, `text_layout.rs`, `text_wrapper.rs`, `input.rs`). GPUI provides text LAYOUT and shaping, and an `input` example exists, but there is no drop-in rich multi-line editor with selection/IME/undo: that must be built on top, confirming the ED4 risk. Next spike step: build the `input` example from the pinned source and measure how much editing behavior it gives for free. Decision (build-on-primitive vs rope-crate model) stays deferred to that step.

## Verdict

Green on "does it run here," amber on "is the dependency safe to build a product on." Proceed, but with a pinned source and a thin shell wrapper isolating the unstable entrypoint. Do the text-input spike before committing to the editor substrate.
