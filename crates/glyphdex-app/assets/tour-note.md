---
title: Example note (tour)
canvases:
  arch: {"type":"excalidraw","version":2,"elements":[{"id":"c","type":"rectangle","x":0,"y":40,"width":160,"height":80,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"#a5d8ff","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":3},"isDeleted":false,"boundElements":[{"id":"a1","type":"arrow"},{"id":"tc","type":"text"}]},{"id":"g","type":"rectangle","x":280,"y":40,"width":160,"height":80,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"#d0bfff","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":3},"isDeleted":false,"boundElements":[{"id":"a1","type":"arrow"},{"id":"a2","type":"arrow"},{"id":"a3","type":"arrow"},{"id":"tg","type":"text"}]},{"id":"sa","type":"rectangle","x":560,"y":0,"width":160,"height":70,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"#b2f2bb","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":3},"isDeleted":false,"boundElements":[{"id":"a3","type":"arrow"},{"id":"tsa","type":"text"}]},{"id":"sb","type":"rectangle","x":560,"y":100,"width":160,"height":70,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"#b2f2bb","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":3},"isDeleted":false,"boundElements":[{"id":"a2","type":"arrow"},{"id":"tsb","type":"text"}]},{"id":"a1","type":"arrow","x":162,"y":80,"width":116,"height":0,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"points":[[0,0],[116,0]],"startBinding":{"elementId":"c","focus":0,"gap":2},"endBinding":{"elementId":"g","focus":0,"gap":2},"startArrowhead":null,"endArrowhead":"arrow","isDeleted":false},{"id":"a2","type":"arrow","x":442,"y":80,"width":116,"height":55,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":2},"points":[[0,0],[58,22],[116,55]],"startBinding":{"elementId":"g","focus":0,"gap":2},"endBinding":{"elementId":"sb","focus":0,"gap":2},"startArrowhead":null,"endArrowhead":"arrow","isDeleted":false},{"id":"a3","type":"arrow","x":442,"y":80,"width":116,"height":45,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"roughness":0,"opacity":100,"roundness":{"type":2},"points":[[0,0],[58,-22],[116,-45]],"startBinding":{"elementId":"g","focus":0,"gap":2},"endBinding":{"elementId":"sa","focus":0,"gap":2},"startArrowhead":null,"endArrowhead":"triangle","isDeleted":false},{"id":"tc","type":"text","x":45,"y":67.5,"width":70,"height":25,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":1,"roughness":0,"opacity":100,"text":"Client","fontSize":20,"fontFamily":1,"textAlign":"center","verticalAlign":"middle","containerId":"c","isDeleted":false},{"id":"tg","type":"text","x":315,"y":67.5,"width":90,"height":25,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":1,"roughness":0,"opacity":100,"text":"Gateway","fontSize":20,"fontFamily":1,"textAlign":"center","verticalAlign":"middle","containerId":"g","isDeleted":false},{"id":"tsa","type":"text","x":590,"y":22.5,"width":100,"height":25,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":1,"roughness":0,"opacity":100,"text":"Service A","fontSize":20,"fontFamily":1,"textAlign":"center","verticalAlign":"middle","containerId":"sa","isDeleted":false},{"id":"tsb","type":"text","x":590,"y":122.5,"width":100,"height":25,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":1,"roughness":0,"opacity":100,"text":"Service B","fontSize":20,"fontFamily":1,"textAlign":"center","verticalAlign":"middle","containerId":"sb","isDeleted":false},{"id":"tl","type":"text","x":190,"y":52,"width":60,"height":20,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":1,"roughness":0,"opacity":100,"text":"HTTPS","fontSize":16,"fontFamily":1,"textAlign":"center","verticalAlign":"top","isDeleted":false}],"appState":{}}
---

# An example note

This note exists only for the tour. It is not saved and not part of your dex.

## Text and lists

Notes are plain **Markdown**. Link to a page like [Glyphdex](https://github.com/andreascorti/glyphdex), or to another note with `[[double brackets]]`.

- A list item
- Another one

## Tasks

- [ ] A task with a due date 📅 2030-01-01
- [x] A task that is done

## Code

```rust
fn main() {
    println!("hello");
}
```

## A drawing

{canvas: arch}
