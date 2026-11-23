# ADR 0001: UI framework is GPUI (Rust, GPU-native)

Status: accepted
Date: 2026-11-13

## Context

glyphdex exists to escape Electron's battery and process cost. The core will be Rust. The real decision is the UI layer, because that is what draws pixels and burns power. One feature complicates it: the only mature compatible drawing engine is the `excalidraw` npm library (React + canvas), which pulls toward a web stack. The user chose the high-standard path: go fully native and reimplement the drawer.

## Options considered

### GPUI (chosen)

**Pros:**
- GPU-accelerated retained-mode UI, proven by Zed to deliver a low-power editor of real quality.
- Pure Rust, compiles into one binary, no webview.
- The only option that renders the drawing surface itself natively, the highest battery ceiling.

**Cons:**
- Thin public docs and a small ecosystem.
- Likely need to read Zed's source to learn the API.
- Must reimplement the drawer from scratch.

### Tauri + React frontend

**Pros:**
- Light system webview, far below Electron on disk and idle memory.
- The real Excalidraw library and Mermaid/PlantUML renderers drop in, the user's files work day one.
- Lowest effort to a working product.

**Cons:**
- A webview rendering an active canvas still burns GPU/CPU while drawing; it fixes the shell, not the canvas.
- Not fully native quality.

### Dioxus (webview)

**Pros:**
- Rust all the way up, React-like ergonomics.
- Light webview shell.

**Cons:**
- Native render path is young; webview path still uses a webview.
- Embedding Excalidraw needs JS interop friction.

### egui / Slint

**Pros:**
- Mature, light, pure Rust.

**Cons:**
- Weak rich-text and document story; immediate-mode (egui) is a poor fit for a text-heavy editor.
- No Excalidraw compatibility; wrong tool for a notes app.

## Decision

GPUI, with a Rust core.

## Consequences

- Highest quality and lowest power, at the cost of effort and a thin ecosystem.
- The drawer is a from-scratch build (see `../technical/04-diagram-engine.md`).
- Honest caveat: a large share of the battery win comes not from Rust but from not running the timer-based plugins the user never used. GPUI earns the rest plus an owned product.

## Spike evidence (2026-11-13)

A viability spike (see `../history/research/gpui-viability-spike.md`) confirmed GPUI builds and renders on the user's Mac: both the `gpui-standalone` fork and canonical Zed `gpui` compiled their full trees (Metal platform + shaders) cleanly. Capability risk is low.

Distribution risk is real and now evidenced, not assumed:
- No clean published crate; the canonical path is a git dependency on the Zed monorepo (a moving target), plus several third-party snapshot forks. Maintainers reportedly paused community-facing GPUI work in early 2026.
- The convenience entrypoint (`application()` / `Application::new()`) is not in the public surface of current sources; only `with_platform` is, so "hello window" must be derived per snapshot.
- Heavy build: ~0.5 GB Zed checkout, ~2.6 GB target dir for hello-world.

Mitigations baked into the plan:
- Adopt `gpui-kit`/`gpui-component` (ADR 0007), which pins the matching GPUI release and owns the window/platform bootstrap. This supersedes the earlier "pin a Zed commit + thin shell" mitigation: gpui-kit is the pin.
- Budget for long first builds and large target dirs in CI and fresh clones.
