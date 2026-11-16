---
title: Sample architecture
tags: [export, sample]
---
# Sample architecture

The gateway fans out to [[Workers]] with **bold**, *emphasis*, `code` and a [link](https://example.com).

> [!warning] Heads up
> Callouts become panels.

## Data flow

![diag1](sample-diag1.svg)

- [ ] write the exporter ⏫ 📅 2026-11-20
- [x] read the ADRs

| name | role |
|------|------|
| gateway | fan out |
| worker | execute |

```rust
fn main() {}
```

```mermaid
graph TD
  A --> B
```

Ping @alice about it.
