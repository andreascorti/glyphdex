---
title: Welcome to glyphdex
---

# Welcome to glyphdex

A local-first, AI-native notes app. This is a **hardcoded sample note** rendered through gpui-component's markdown `TextView`, which proves the foundation (ADR 0007) before the vault, index, and inline canvas arrive in later phases.

## What renders here

- headings, **bold**, *italic*, ~~strikethrough~~, and `inline code`
- links like [Design Factory](https://example.com)
- wikilinks such as [[Another note]] (plain text until Phase 5)

## Tasks

- [x] Scaffold the workspace
- [x] Open a window on gpui-component
- [ ] Render an inline canvas block (Phase 2)
- [ ] Bound arrows that re-route (Phase 3, the top risk)

## A table

| Phase | Goal | Risk |
|---|---|---|
| 0 | stack up, icon wired | low |
| 2 | inline canvas via MarkdownPlugin | medium |
| 3 | connector binding | **high** |

## A code block

```rust
fn main() {
    println!("hello, glyphdex");
}
```

> A block quote: the note text stays readable, heavy render data never pollutes the prose.
