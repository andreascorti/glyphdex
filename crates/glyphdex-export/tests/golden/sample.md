---
title: Sample architecture
tags: [export, sample]
canvases:
  diag1: {"type":"excalidraw","version":2,"elements":[{"id":"a","type":"rectangle","x":0,"y":0,"width":120,"height":60,"strokeColor":"#1e1e1e","backgroundColor":"#a5d8ff","fillStyle":"solid","strokeWidth":2,"strokeStyle":"solid","opacity":100,"angle":0,"isDeleted":false,"boundElements":[{"id":"ar","type":"arrow"}]},{"id":"b","type":"rectangle","x":260,"y":0,"width":120,"height":60,"strokeColor":"#1e1e1e","backgroundColor":"#b2f2bb","fillStyle":"solid","strokeWidth":2,"strokeStyle":"solid","opacity":100,"angle":0,"isDeleted":false,"boundElements":[{"id":"ar","type":"arrow"}]},{"id":"ar","type":"arrow","x":120,"y":30,"width":140,"height":0,"angle":0,"strokeColor":"#1e1e1e","strokeWidth":2,"points":[[0,0],[140,0]],"startBinding":{"elementId":"a","focus":0,"gap":0},"endBinding":{"elementId":"b","focus":0,"gap":0},"endArrowhead":"arrow","isDeleted":false},{"id":"t1","type":"text","x":30,"y":20,"width":60,"height":20,"text":"gateway","fontSize":16,"strokeColor":"#1e1e1e","angle":0,"isDeleted":false},{"id":"t2","type":"text","x":300,"y":20,"width":60,"height":20,"text":"worker","fontSize":16,"strokeColor":"#1e1e1e","angle":0,"isDeleted":false}],"appState":{"viewBackgroundColor":"#ffffff"}}
---
# Sample architecture

The gateway fans out to [[Workers]] with **bold**, *emphasis*, `code` and a [link](https://example.com).

> [!warning] Heads up
> Callouts become panels.

## Data flow

{canvas: diag1}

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
