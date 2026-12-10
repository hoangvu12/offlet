# How real editors avoid redrawing everything, and what Offlet can take from them

Research date: 2026-12-11. Read-only research: nothing was built or run.

Sources:

- **Offlet** at `6ef1ddd` (Release 0.2.4), plus PRs #92, #96, #98 and #100 (`gh pr view`), and the unmerged branch `origin/docx-lag-paint-layers` (`6664509`).
- **zgx fork** `hoangvu12/zgx` at `96001f4` (the rev Offlet pins in `Cargo.toml`), read with `gh api`. Below, `ZGX/` = `https://github.com/hoangvu12/zgx/blob/96001f4280a64f77a2a997402d4e13f1051deb7d/crates/`.
- **BetterOffice** 0.6.0 from the local cargo registry. `DE/` = `betteroffice-docx-edit-0.6.0/src`, as in `docx-findings.md`.
- **Other editors** from primary sources only: official docs, the authors' design docs, blogs and talks, and source code pinned to a commit. Each section names its snapshot.

Anything inferred, or without a primary source, is marked **Unverified**. "Verified" means read in source or docs, not run.

---

## Summary

- **Fast editors do two separate jobs.** They work out which part of the *layout* changed, and they avoid repainting *pixels* that didn't change. Offlet's engine side already does the first job reasonably well: it re-lays out one page and shifts the rest (#92, #100). Most of the remaining cost is in the second job.
- **Enter moves everything below the caret down a line.** Code editors (VS Code, CodeMirror) keep each line as its own object and only change where it sits. LibreOffice Writer marks the paragraphs below as "moved, not changed", so it doesn't break their lines again. Both still repaint the moved text.
- **Browsers don't reuse pixels for text that moves inside one layer.** Chrome and Firefox redraw it, quickly, on the GPU. Pixels are reused without redrawing only when content scrolls or sits in its own layer. Offlet draws each page as one picture on the CPU, so the moved text is drawn again. Under software rendering (WARP), that is the ~330 ms.
- **zgx already has the two tools this needs, but Offlet doesn't use them for this.** zgx can move an already-drawn canvas without redrawing it, and it can copy pixels on the GPU when a scroll view scrolls. Offlet's Word view scrolls by moving its page canvases rather than through a scroll view, and a moved paragraph is not a move as far as zgx can tell.
- **The first key after scrolling redraws the whole page because of one check in zgx.** zgx's "redraw only the changed part" path is skipped whenever the page has moved since it was last drawn. That's a small fix in zgx.
- **A new font costs ~2 s because BetterOffice discards its paragraph measurements when the set of fonts changes.** Offlet's Enter trick applies here too: show the current page now and finish the rest of the document when the user pauses. The real fix is a change in BetterOffice.
- **The Markdown editor redraws only changed lines, but rereads the whole file on every keystroke.** That's fine for normal files and grows with file size. Typst and Xi reparse or rewrap only the edited part.
- **Top recommendation:**
  1. Fix the zgx check so the first key after a scroll is a normal key.
  2. Re-measure the branch `docx-lag-paint-layers`, which already draws each paragraph as its own canvas. It hasn't been measured since #98 and #100 landed.
  3. If WARP still spends most of the time compositing, teach zgx to treat "the text below moved down" like a scroll and copy those pixels on the GPU.

---

## 0. Offlet today: why Enter, the first key after a scroll, and a new font cost what they do

Everything in this section is verified in source unless marked otherwise.

**The Word page path**

- **The engine thread.** It edits and lays out the document. For a body edit it re-measures one block, rebuilds that page's display list from the edited fragment to the page's end (`src/docx/engine.rs:935-1042`; the `reflow` branch is at `:970-991`, the splice at `:1032-1037`), and records a doc-position shift for later pages (`edited_page`, `:1044-1048`). `changes()` sends only those pages and shifts (`:222-229`). The UI applies the shift to its own copy (`apply_returning_changed_pages`, `:1312-1340`).
- **One canvas per page.** Each visible page is one zgx `canvas` node. It is an absolutely positioned, window-sized box, placed by `canvas_view(CanvasView { x, y, scale })`. That box is re-recorded only when the page's `version` goes up (`src/docx/pages.rs:834-872`, versions at `:109-119`). Only visible pages are mounted (`visible`, `:343-346`, used by `keyed` at `:502-508`).
- **Scrolling.** Scrolling changes `app.scroll`. That changes every page canvas's `CanvasView` (`origin`, `:338-341`). The Word view does not use a zgx scroll view.
- **Glyphs are paths.** Every glyph is a separate filled path built from its outline (`src/docx/paint.rs:213-235`). zgx rasterizes those fills on the CPU (tiny-skia) into the page's texture. There is no glyph bitmap cache.

**How zgx repaints a changed canvas since #98** (`96001f4`)

- **Finding the change.** `Canvas::changed_from` compares the old and new command lists. It strips the longest common prefix and suffix, widens the remainder to whole clips, and returns the bounds of what's left (`ZGX/zgx/src/canvas.rs#L1078`).
- **Damage and repaint.** The scene damages just those bounds (`ZGX/zgx/src/scene.rs#L8314`, `damage_canvas_change` at `#L8346`). `CanvasCache::patch` rasterizes only that part into the kept pixels (`ZGX/zgx-gpu/src/canvas.rs#L1380-L1452`). The renderer then writes that part into the existing texture in place (`patch_texture`, `ZGX/zgx-gpu/src/lib.rs#L15355`).
- **When `patch` refuses.** It gives up and the whole visible part is rasterized again in two cases:
  - the canvas's view differs from the one its pixels were drawn under: `entry.view != view` (`canvas.rs#L1400`);
  - the changed part is more than half of the raster: `area(part) * 2 > area(region)` (`canvas.rs#L1413`).

**Why Enter costs ~330 ms under WARP**

- After Enter, every glyph below the caret has a new `y`. To `changed_from`, every command from the caret to the end of the body is different. Only what is drawn after the body (notes, front borders) can match as a common suffix.
- So the damaged part is the caret line to the bottom of the page: 553k px in #100.
- #100 measured the CPU side of that frame at 22 ms and attributed ~270 ms to "WARP drawing the 553k pixels". That covers the texture write of the patched rows plus compositing the damaged region.
- **Unverified:** how those ~270 ms split between upload and compositing. #98 measured a whole 6.7 MB page upload at 250–320 ms under WARP. By proportion, the ~2.2 MB patch would be ~80–110 ms of upload, but that is arithmetic, not a measurement.

**Why the first key after a scroll costs a full redraw**

- Scrolling changes the page canvas's `CanvasView`. On scroll, zgx moves the old raster by whole device pixels without rasterizing (`get_panned`, `canvas.rs#L1035-L1054`). The entry still remembers the view the pixels were drawn under.
- On the next key, `patch` sees `entry.view != view` and refuses. The whole visible part of the page is rasterized again.
- #100 measured 1.2 s for that key, with 2.4M px damaged. The refusal is verified in code. **Unverified:** which scene-side rule widened the damage to the whole window.

**Why a new font costs ~2 s**

- `relayout_with_new_faces` runs the full `layout_document_with_regions_retained` whenever the font-chain map changes (`src/docx/engine.rs:621-633`).
- In BetterOffice, the measurement fingerprint includes `measure_font_cache_identity(&measurement.font_chains)` (`DE/engine.rs:7931-7937`). The resident (incremental) measure returns `None`, meaning "measure the whole story", when `measured_with != measurement_fingerprint` (`DE/engine.rs:10611-10617`).
- BetterOffice does have per-block font dependency checks (`font_dependency_matches`, `DE/engine.rs:10550-10572`, used at `:10726`). The fingerprint gate stops them from being used when the font set changes.

**The Markdown path**

- **The view.** One zgx `text_area` with a per-line styler, insets and marks (`src/markdown/view.rs:351-366`). After an edit only the changed lines are restyled (`restyle_lines`, `:725`, `:753`), using the zgx fork's index-based styler (commit `455cdaa`, "A text area can be styled by line index, and restyled a range at a time").
- **Per keystroke, though, several steps are O(document):**
  - The whole text arrives through the value signal. `Note::typed` finds the common prefix and suffix over the whole display text (`src/markdown/editor.rs:153-162`), and `push` does it again (`view.rs:741-748`).
  - A text edit splices the source and calls `reparse()`, which runs `parse::parse` over the whole source (`src/markdown/blocks.rs:217-232`; called at `:495`, `:509` and `:557` on the typing path).
  - `reindex()` walks every block (`editor.rs:644-656`).
  - `place()` walks every block on each draw to position tables and images (`view.rs:504-533`).
- None of this has been timed. **Unverified** whether it is noticeable below a few hundred KB.

---

## 1. Ideas that recur across editors

| Idea | What it means | Who does it |
|---|---|---|
| **Store sizes, not positions** | Keep per-node lengths, line counts or heights in a tree. A line's offset or y is a sum computed on lookup. An insert then shifts everything below for free. | Zed SumTree, CodeMirror `HeightMap`, VS Code piece tree and `LinesLayout`, Writer frames (position recomputed by `MakePos`) |
| **Reuse by identity** | Unchanged nodes are the same object (or key), so "did it change?" is a pointer or key compare. | ProseMirror, Lexical, Zed (line shaping cache keyed by text and font, not position) |
| **Moved is not changed** | Keep separate "position invalid" and "content invalid" flags. A moved block gets a new offset, not a new layout. | Writer (`InvalidatePos` vs `InvalidateSize`), VS Code (`style.top` writes only), CodeMirror (block flow) |
| **Viewport only** | Lay out and draw only what's visible plus a margin, with estimated heights elsewhere. | CodeMirror, VS Code, Zed, Writer (visible pages synchronously, the rest idle) |
| **Layers** | Content in its own layer or texture can move without being redrawn; the compositor just moves it. | Chromium composited layers, VS Code's GPU canvas moved by CSS transform |
| **Damage rects** | Track which screen rectangles changed and present only those. | Chromium `DamageTracker`, WebRender dirty rects, Writer `SwRegionRects`, zgx (Present1 dirty rects) |
| **Scroll-blit** | Copy the pixels you already have and draw only the exposed strip. | Win32 `ScrollDC`, DXGI `Present1` scroll rect, Writer via VCL `Scroll`, zgx scroll copies |
| **Idle layout** | Lay out what's visible now and the rest when the user pauses, interruptibly. | Writer `SwLayIdle`, Word background repagination, Bravo |

The less obvious finding: **almost no editor reuses pixels for content that moved inside one layer.** Browsers, Writer and Zed all redraw moved text. They make redrawing cheap with GPU glyph atlases, or keep lines as separate objects. Pixels get reused only for scrolling, for composited layers, and in a few special cases (VS Code's minimap, the DXGI scroll-rect example). Offlet is unusual because a redraw is expensive for it: CPU path raster plus a texture upload, under WARP. That is why pixel reuse pays off more for Offlet than for the editors studied here.

---

## 2. The editors

### 2.1 Lexical (Meta)

Snapshot: `meta/lexical` `main` @ `5493bc7` (2026-12-10); `facebook/lexical` now redirects there. `L/` = `https://github.com/meta/lexical/blob/5493bc7563870dc4a660e87407a76f01b5cd616c/`.

**1. Model and edits**
- An `EditorState` is "an immutable snapshot of the document: a tree of nodes under a single `RootNode`, plus a selection" (https://lexical.dev/docs/intro). In code it is a `Map<NodeKey, LexicalNode>` (`L/packages/lexical/src/LexicalEditorState.ts#L209`).
- Children are a doubly linked list of keys (`__first`, `__last`, `__prev`, `__next`). Keys are runtime counters that are "never serialized" (https://lexical.dev/docs/concepts/key-management).
- Edits are imperative mutations inside `editor.update(fn)` on a pending copy ("Lexical uses double-buffering", https://lexical.dev/docs/concepts/updates). The copy is a shallow clone of the whole map (`cloneEditorState`, `LexicalEditorState.ts#L86`), so it is O(nodes) per update.
- `getWritable()` clones a node on first write and marks it dirty (`L/packages/lexical/src/LexicalNode.ts#L1633-L1671`).

**2. Incremental update**
- Dirty nodes go into `_dirtyLeaves` and `_dirtyElements`, and their ancestors are marked "dirty because a descendant changed" (`L/packages/lexical/src/LexicalUtils.ts#L528-L631`).
- The reconciler "changes only the parts of the DOM that belong to nodes the updates changed" (https://lexical.dev/docs/concepts/updates). A clean, identical node returns without touching the DOM (`L/packages/lexical/src/LexicalReconciler.ts#L1793-L2066`).
- Children are diffed by key with a two-pointer walk (`#L2102-L2221`). There is a fast path when the dirty children are a contiguous suffix (`#L1142-L1330`).
- **Enter mid-document:** `insertParagraph` splits the text node and creates one paragraph. The root's child diff walks all top-level children, but only the split paragraph's text and one new `<p>` are written (`L/packages/lexical/src/LexicalSelection.ts#L1433-L1475`).

**3. Rendering**
- One DOM element per node, reused by key. Moved nodes have their DOM moved, not recreated (`LexicalReconciler.ts#L2169-L2179`).
- No virtualization: "Lexical does not do any rendering virtualization at all. All lexical nodes have at least one DOM element" (maintainer, https://github.com/meta/lexical/issues/7422#issuecomment-2778740046).
- Per-keystroke cost stays O(n) because of the two map clones. A 5k-paragraph profile reported in that issue put `reconcileRoot` at ~74% and `cloneEditorState` at ~23% (**Unverified** that these figures still hold).

**4. Undo and selection**
- A selection point is `(node key, offset, type)` (`LexicalSelection.ts#L179-L182`). Edits elsewhere never shift it, because offsets are local to the node. Mutating methods fix up points themselves.
- Undo stores whole `EditorState` snapshots (`L/packages/lexical-history/src/index.ts#L60-L75`). Restoring one triggers a full reconcile that reuses DOM by key (`L/packages/lexical/src/LexicalEditor.ts#L1835-L1863`). The maintainer says it "is not memory efficient when you have documents with a lot of nodes" (issue above).

### 2.2 ProseMirror

Snapshot: the GitHub repos are archived and moved to `code.haverbeke.berlin`. prosemirror-view `5650f84` (2026-12-09), prosemirror-transform 1.12.8, prosemirror-history 1.5.3. `PM/<repo>/<file>` = `https://code.haverbeke.berlin/prosemirror/<repo>/src/commit/<sha>/<file>`.

**1. Model and edits**
- The document is an immutable tree that "will share all sub-nodes that didn't change with the original document value" (https://prosemirror.net/docs/guide/#doc). Children are plain arrays (`Fragment`), so changing a child copies the parent's array (`PM/prosemirror-model/src/fragment.ts#L115-L121`).
- There are no node IDs. Positions are integers.
- Edits are `Step`s (`apply`, `invert`, `map`, `getMap`) collected in a `Transaction` (`PM/prosemirror-transform/src/step.ts#L16-L40`). Enter (`splitBlock`) is one `ReplaceStep` whose map is `[pos, 0, 2]`.

**2. Incremental update**
- The view keeps a `ViewDesc` tree mirroring the DOM, used for "Incremental redrawing when the document changes" (`PM/prosemirror-view/src/viewdesc.ts#L126-L166`).
- `updateChildren` walks the new children. It reuses descs whose node is the *identical object* (`preMatch` scans from the end), updates same-markup nodes in place (a text update just sets `nodeValue`), and creates new descs only for new nodes (`viewdesc.ts#L686-L735`, `#L1080-L1376`).
- Decorations are a persistent tree "mapped forward through changes" (https://prosemirror.net/docs/guide/#view).
- **Enter mid-document:** O(top-level children) of JS comparison work. The DOM gets one shortened text node and one new `<p>`.

**3. Rendering**
- DOM reuse by node identity. No viewporting: "Viewport-based drawing is out of scope for ProseMirror" (Marijn Haverbeke, https://discuss.prosemirror.net/t/optimize-prosemirror-view-with-intersection-observer-api/3580). The whole document is in the DOM.

**4. Undo and selection**
- Every position is mapped through `StepMap`s. A `Mapping` chains them and records "mirror" pairs, so an edit followed by its undo maps back losslessly (`PM/prosemirror-transform/src/map.ts#L68-L250`).
- Selections are mapped after each step (`PM/prosemirror-state/src/transaction.ts#L71-L77`).
- History stores **inverted steps plus maps**, not snapshots. Changes that aren't in the history (remote edits) still add their maps, so older undo steps are rebased over them (`PM/prosemirror-history/src/history.ts`). Collab rebasing uses the same machinery (`PM/prosemirror-collab/src/collab.ts#L14-L32`).

### 2.3 CodeMirror 6

Snapshot: `codemirror/view` @ `fbff59b`, `codemirror/state` @ `9c80127`, `codemirror/commands` @ `5b9bac9`. `CMV/`, `CMS/` and `CMC/` = `https://github.com/codemirror/{view,state,commands}/blob/<sha>/`. In 6.39.0 (2025-12-08) the drawing layer was replaced by `tile.ts`/`buildtile.ts`, so write-ups that mention `ContentView` describe the old code.

**1. Model and edits**
- `Text` is an immutable 32-way B-tree of line arrays. An edit copies O(log n) nodes along one path (`CMS/src/text.ts#L281-L300`).
- A change is a value, `ChangeSet`: flat `(oldLen, insLen)` pairs with `apply`, `invert`, `compose` and `map` (`CMS/src/change.ts#L18-L31`, `#L196-L251`). "Document changes are themselves values" (https://codemirror.net/docs/guide/).

**2. Incremental layout**
- A `HeightMap` tree holds line heights: "initially estimated, measured accurately when content is drawn" (guide). An edit replaces only the changed lines' nodes (`HeightMap.applyChanges`, `CMV/src/heightmap.ts#L183-L201`). Lines below get new tops for free, because tops are sums.
- The viewport is the visible range plus 1000 px (`CMV/src/viewstate.ts#L52-L60`). A scroll anchor is mapped through each change and used to correct `scrollTop` after measuring (`#L225-L256`).
- Only drawn lines are measured, in a read/write cycle once per animation frame (`CMV/src/editorview.ts#L413-L506`).

**3. Rendering**
- Only the viewport is in the DOM. Undrawn regions are a single spacer `div` each (`CMV/src/docview.ts#L669-L685`).
- The tile diff preserves untouched tiles whole and rebuilds only changed lines, recycling DOM nodes (`CMV/src/buildtile.ts#L395-L435`; "All composite tiles that are touched by changes are rebuilt, reusing as much of the old tree ... as possible").
- **Enter in a 100k-line file:** one line tile is rebuilt and one is inserted. Lines below move by normal block flow, with no `top` writes. The browser then lays out and repaints the moved region itself.

**4. Undo and selection**
- Selections are mapped with `mapPos(pos, assoc)` (`CMS/src/change.ts#L104-L121`).
- History stores inverted change sets plus selections, groups edits within 500 ms, and maps stored events lazily through edits that aren't in the history (`CMC/src/history.ts#L157-L212`, `#L273-L305`).

### 2.4 VS Code / Monaco

Snapshot: `microsoft/vscode` @ `ed8c4d4`. `VS/` = `https://github.com/microsoft/vscode/blob/ed8c4d4aee9661a5285f65b028641b46a4a53b2a/`.

**1. Model and edits**
- The text is a piece tree: pieces in a red-black tree whose nodes store "the text length and the line break count of a node's left subtree" ("Text Buffer Reimplementation", 2018, https://code.visualstudio.com/blogs/2018/03/23/text-buffer-reimplementation; `VS/src/vs/editor/common/model/pieceTreeTextBuffer/pieceTreeBase.ts#L401-L443`).
- The model is mutable. Edits emit raw line events (`LinesInserted`, `LineChanged`) for the view (`VS/src/vs/editor/common/model/textModel.ts#L1503-L1601`).

**2. Incremental layout**
- Wrapping is recomputed only for changed lines. View-line counts sit in a prefix-sum structure that is invalidated from the edit point (`VS/src/vs/editor/common/viewModel/viewModelLines.ts#L356-L391`).
- Vertical positions are computed, never measured. `LinesLayout` stores no per-line tops, only lines with custom heights and view zones, each in a prefix-summed array (`VS/src/vs/editor/common/viewLayout/linesLayout.ts#L486-L499`, `lineHeights.ts#L56-L151`). Inserting a line costs O(zones + custom heights).

**3. Rendering**
- **DOM path.** `RenderedLinesCollection` holds one object per rendered line (`VS/src/vs/editor/browser/view/viewLayer.ts#L43-L251`). On Enter inside the rendered range it:
  - splices in one new line object;
  - marks the edited line invalid;
  - leaves every other line's DOM alone, only writing `style.top` where it changed (`FastDomNode.setTop` skips unchanged values, `VS/src/vs/base/browser/fastDomNode.ts#L73-L79`).

  `ViewLine.renderLine` returns early when its render input is equal (`VS/src/vs/editor/browser/viewParts/viewLines/viewLine.ts#L103-L236`). So moved lines are repositioned, not re-rendered. The browser still repaints the pixels.
- **GPU path (current).** `@vscode/editor-view` is Rust compiled to WASM, shipped in 1.149 (https://code.visualstudio.com/updates/v1_149). Its source isn't in the OSS repo, so what follows comes from the integration README and adapter (`VS/src/vs/editor/browser/viewParts/editorViewGpu/README.md`):
  - surfaces "keep their pixels between frames and redraw only the horizontal bands whose content changed";
  - a pure scroll within ¼-viewport overscan "neither syncs the renderer nor draws", because a CSS transform moves the canvas;
  - one glyph atlas per window.

  **Unverified:** whether bands that merely moved after Enter are copied or redrawn.
- **Minimap.** The minimap copies the pixel rows of unchanged lines from the previous frame's `ImageData` and rasterizes only the lines it needs (`VS/src/vs/editor/browser/viewParts/minimap/minimap.ts#L2580-L2660`). This is a CPU-side "move the pixels" path, the closest analogue to what Offlet needs.

**4. Undo and selection**
- `EditStack` stores inverse text changes plus the selections before and after, serialized compactly (`VS/src/vs/editor/common/model/editStack.ts#L24-L60`, `#L384-L451`).
- Cursors are tracked ranges with stickiness, in an interval tree whose nodes hold relative deltas, so an edit shifts everything after it lazily (`VS/src/vs/editor/common/model/intervalTree.ts#L306-L333`).

### 2.5 Zed / GPUI

Snapshot: Zed `9d87420` (2026-12-10). GPUI and `sum_tree` now live in `zed-industries/gpui@7272919`. `ZED/` = `https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/`, `GPUI/` = `https://github.com/zed-industries/gpui/blob/72729192efec27c9f1072f5fba3c272dc38ee2fa/`.

**1. Model and edits**
- Everything is a `SumTree`: a copy-on-write B+ tree in which each node stores its children's summaries (`GPUI/crates/sum_tree/src/sum_tree.rs#L15-L17`). "There are over 20 uses of the SumTree in Zed" ("Rope & SumTree", Zed blog, 2024-04-23, https://zed.dev/blog/zed-decoded-rope-sumtree).
- The `Rope` is a SumTree of 128-byte chunks with bitmaps for newlines, chars and UTF-16 (`ZED/crates/rope/src/chunk.rs#L8-L33`).
- The buffer is a CRDT. "We can treat every piece of text that's ever been inserted as immutable"; deletions are tombstones (Nathan Sobo, Zed blog, 2022-12-01, https://zed.dev/blog/crdts; `ZED/crates/text/src/text.rs#L113-L124`).
- An edit slices the fragment tree, inserts one fragment and appends the shared suffix (`text.rs#L1906-L2060`). It emits a `Patch` of old→new ranges.

**2. Incremental layout**
- The display map is a pipeline of layers: Inlay → Fold → Tab → Wrap → Block (`ZED/crates/editor/src/display_map.rs#L1-L57`). Each layer `sync`s a `Patch` into a patch of its own coordinates. TabMap has no tree and expands tabs on the fly.
- `WrapSnapshot::update` re-wraps only the edited rows and `append`s the old tail as shared subtrees (`ZED/crates/editor/src/display_map/wrap_map.rs#L587-L765`). Under 100 rows it runs synchronously. Otherwise it runs in the background with a 1 ms wait and an interpolated guess (`#L382-L476`).
- **Rows below get their new numbers for free**, because a display row is a sum of summaries and is never stored.

**3. Rendering**
- A frame is drawn only when a view is dirty (`GPUI/crates/gpui/src/window.rs#L2354-L2395`). The element tree is rebuilt from the root, but cached views replay their previous frame's primitives (`GPUI/crates/gpui/src/view.rs#L540-L553`, `scene.rs#L286-L304`).
- The editor lays out only visible rows (`ZED/crates/editor/src/element.rs` ~L8911-8920).
- Line shaping is cached across frames by text, font runs and wrap width; **not by colour or position** (`GPUI/crates/gpui/src/text_system/line_layout.rs#L669-L800`, `#L986-L1003`). Lines that only moved hit the cache.
- **No damage tracking.** The Metal, DirectX 11 and wgpu renderers clear and redraw the whole window on every drawn frame (`GPUI/crates/gpui_d3d11/src/directx_renderer.rs#L399-L460`, `Present(0, …)` with no dirty rects). Glyphs come from a GPU atlas with subpixel variants ("Leveraging Rust and the GPU to render user interfaces at 120 FPS", Zed blog, 2023-03-07, https://zed.dev/blog/videogame).
- After Enter, Zed reshapes two lines and redraws the whole window on the GPU. That is cheap on a real GPU. It would not be cheap under WARP (inference).

**4. Undo and selection**
- Anchors are `(insertion id, offset, bias)` into immutable insertions, so they survive any edit with no remap pass (`ZED/crates/text/src/anchor.rs#L8-L28`).
- Undo flips per-edit undo counts, an odd count meaning undone (`ZED/crates/text/src/undo_map.rs`; `text.rs#L3144-L3146`). Selections are stored per transaction.

### 2.6 Xi editor

Snapshot: `xi-editor` `a2dea30`, `xi-mac` `6ce150a`. `XI/` = `https://github.com/xi-editor/xi-editor/blob/a2dea3059312795c77caadc639df49bf8a7008eb/`.

**1. Model and edits**
- A persistent B-tree rope (`XI/rust/rope/src/tree.rs#L22-L138`). Edits are `Delta`s of `Copy`/`Insert` elements (`XI/rust/rope/src/delta.rs#L28-L50`).
- The `Engine` is a CRDT over a "union string" of everything ever inserted, plus tombstones (`XI/rust/rope/src/engine.rs#L43-L156`; https://xi-editor.io/docs/crdt-details.html).

**2. Incremental layout**
- The core owns line wrapping. An edit re-wraps the edited logical paragraph and returns `InvalLines { start, inval_count, new_count }` (`XI/rust/core-lib/src/linewrap.rs#L286-L345`).
- The front end keeps a line cache, and the core mirrors it (`line_cache_shadow.rs`). Updates are `copy`/`skip`/`invalidate`/`ins` ops (https://xi-editor.io/docs/frontend-protocol.html). After Enter, lines below are `copy` ops, a pure offset.

**3. Rendering**
- xi-mac's `EditView` clears its OpenGL layer and redraws the visible lines on every paint, using a Core Text glyph atlas (`xi-mac/Sources/XiEditor/EditView.swift#L467-L483`). The protocol is incremental; the paint is not.
- Raph Levien's retrospective: "I now firmly believe that the process separation between front-end and core was not a good idea" ("xi-editor retrospective", 2020-06-27, https://raphlinus.github.io/xi/2020/06/27/xi-retrospective.html). Talk: "Xi: an editor for the next 20 years", Recurse Center Localhost, 2018 (https://www.youtube.com/watch?v=4FbQre9VQLI).

**4. Undo and selection**
- Undo toggles undo groups and shuffles characters between text and tombstones (`engine.rs#L495-L547`).
- Selections are offsets remapped through each delta (`XI/rust/core-lib/src/selection.rs#L206-L227`).

### 2.7 Briefly: Lapce/Floem, Helix, and Raph Levien's later work

Snapshots: Lapce `fbd06b3`, Floem `31fa8f4`, Helix `ffcec2e`, Parley `5a15ec0`.

- **Lapce/Floem.**
  - The buffer is Xi's engine without the CRDT merge (`floem/editor-core/src/buffer/mod.rs#L75-L94`).
  - Its text layout cache is **cleared entirely on every edit** (`floem/src/views/editor/visual_line.rs#L897-L906`), and visible lines are re-laid out lazily.
  - Painting starts from the root every frame (`floem/src/window_handle.rs#L655-L694`). Floem builds the view tree "only once" and updates it reactively (https://github.com/lapce/floem).
- **Helix.**
  - ropey plus OT-style `ChangeSet`s. History is a tree of transactions with stored inversions (`helix-core/src/history.rs#L1-L66`).
  - Soft wrap is recomputed for the visible region on every render (`helix-core/src/doc_formatter.rs#L1-L10`).
  - Output is a full cell buffer diffed against the previous one, so only changed terminal cells are written (`helix-tui/src/buffer.rs#L748-L773`). That is damage found by diffing frames, not by tracking edits.
- **Raph Levien's later work.**
  - Xilem diffs view trees against a retained widget tree, with a `Memoize` node ("Xilem: an architecture for UI in Rust", 2022, https://raphlinus.github.io/rust/gui/2022/05/07/ui-architecture.html).
  - Vello re-encodes scenes per frame and reuses sub-scenes by appending them (https://github.com/linebender/vello).
  - Parley's `PlainEditor` rebuilds the whole layout when dirty (`parley/src/editing/editor.rs#L1174-L1176`). It targets text fields, not documents.

### 2.8 Google Docs

Google has published very little.

**1. Model and edits**
- The only official design description is the 2010 series. "A document is stored as a series of chronological changes", and "all edits boil down to three basic types of changes: inserting text, deleting text, and applying styles to a range of text", merged by operational transformation (John Day-Richter, Google Drive blog, 2010-09-21/22, https://drive.googleblog.com/2010/09/whats-different-about-new-google-docs_22.html).
- The public REST API is consistent with this: `batchUpdate` with `targetRevisionId`, where "the API client can be thought of as another collaborator" (https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/batchUpdate).

**2. Incremental layout**
- 2010: "We wrote a brand new editing surface and layout engine, entirely in JavaScript". Typing measures the new character and pushes the following characters and lines over (Jeff Harris, https://drive.googleblog.com/2010/05/whats-different-about-new-google-docs.html).
- Nothing public describes pagination. **Unverified.**

**3. Rendering**
- The 2021 move to canvas was "to improve performance and improve consistency" (https://workspaceupdates.googleblog.com/2021/05/Google-Docs-Canvas-Based-Rendering-Update.html). Nothing more is official.
- DOM class names seen by third parties (`kix-canvas-tile-content`, `kix-rotatingtilemanager`) suggest a pool of reused canvas tiles (https://gist.github.com/gzomer/2b809174ce380fced61040005a9a9576). **Unverified.**

**4. Undo and selection**
- OT with one pending change at a time and optimistic local application (https://drive.googleblog.com/2010/09/whats-different-about-new-google-docs.html).
- How cursors and undo are transformed is not published. **Unverified.**

### 2.9 LibreOffice Writer

Snapshot: `LibreOffice/core` @ `532f146` (master, Dec 2026). `LO/` = `https://github.com/LibreOffice/core/blob/532f1460e833a26dd1c675f68978f347ff015b57/`. Collabora Online `online.mirror` @ `c016b76`.

Writer is the closest analogue to Offlet's Word view: a paginated layout, a CPU painter, and an idle layout pass.

**1. Model and edits**
- `SwNodes` is "Basically a (fancy) array of `SwNode` pointers", with start and end nodes encoding the tree (https://docs.libreoffice.org/sw.html). It is stored in 1000-entry blocks (`LO/sw/inc/bparr.hxx`).
- Edits are imperative calls that record `SwUndo` objects. Enter is `SplitNode` → `SwTextNode::SplitContentNode`, which creates a node "in front" holding the first half; the original keeps its frames (`LO/sw/source/core/doc/DocumentContentOperationsManager.cxx#L3469-L3608`, `LO/sw/source/core/txtnode/ndtxt.cxx#L451-L510`).

**2. Incremental layout**
- **Three independent validity flags per layout frame:** size, print area and position (`LO/sw/source/core/inc/frame.hxx#L799-L860`).
- `MakeAll` calls `MakePos()` when only the position is invalid. A text frame that only moved keeps its lines, unless floating objects, a text grid or anchored objects need a reformat (`LO/sw/source/core/layout/calcmove.cxx#L1486-L1652`, `LO/sw/source/core/text/txtfrm.cxx#L2982-L3031`).
- A frame that moved invalidates the next frame's position, so the move ripples down (`LO/sw/source/core/layout/frmtool.cxx#L193-L213`).
- **Inside an edited paragraph,** line breaking restarts at the edited line (backing up one line), and stops once line ends line up again and the delta is zero (`LO/sw/source/core/text/frmform.cxx#L1537-L1677`, `#L1768-L1858`).
- **Visible pages first, the rest in idle.**
  - At the end of each action, `SwLayAction` formats only visible pages (`IsShortCut`, `LO/sw/source/core/layout/layact.cxx#L1059-L1160`; `LO/sw/source/core/view/viewsh.cxx#L342-L350`).
  - `SwLayIdle` runs the rest at lowest priority and stops on any input (`layact.cxx#L2401-L2472`, `#L90-L100`).
  - Miklos Vajna on making LibreOfficeKit honour this: time to first tile went "from 963 ms to 14 ms" (https://vmiklos.hu/blog/sw-anyinput-lok.html, 2024).
- Since October 2025, each text frame owns its line layout. The global cache was removed in commit [62af1f9b3c11](https://github.com/LibreOffice/core/commit/62af1f9b3c11288f932447d1076e97c7d4454e40).

**3. Rendering**
- Layout collects paint rectangles: the changed lines of edited paragraphs, the **whole area of every moved paragraph** (`SetCompletePaint`), and the strip a frame grew or shrank by. These are clipped to the visible area, merged and painted once (`layact.cxx#L209-L257`, `LO/sw/source/core/view/viewimp.cxx#L122-L150`, `viewsh.cxx#L357-L431`).
- So after Enter, **everything from the caret to the bottom of the visible page is repainted. No blit is used for moved content.**
- **Scrolling does blit.** `VisPortChgd` → `Window::Scroll` → `CopyArea`, then only the exposed strip is painted. This holds unless the window is double-buffered, which is opt-in (`viewsh.cxx#L1324-L1460`, `LO/vcl/source/window/paint.cxx#L1563-L1627`). **Partly Unverified** for backends that force double buffering.
- **Tiled rendering (LibreOfficeKit / Collabora Online).**
  - Invalidations become `LOK_CALLBACK_INVALIDATE_TILES` rectangles in twips (`LO/include/LibreOfficeKit/LibreOfficeKitEnums.h#L120-L130`), coalesced before sending (`LO/desktop/source/lib/init.cxx#L2087-L2180`).
  - The browser re-requests only the 256 px tiles they hit (`online.mirror/browser/src/layer/tile/CanvasTileLayer.js#L1313-L1331`).
  - Michael Meeks gives the rationale: caching "large chunks of the document content both on the server and in the client's browser" (https://www.collaboraoffice.com/blog/team-blog-libreoffice-online-technical-background/).
  - Talk: Miklos Vajna, "Writer layout in Collabora Online", Collabora Online Tea Time Trainings, 2025-06-26 (https://speakerdeck.com/vmiklos/writer-layout-in-collabora-online).

**4. Undo and selection**
- Live positions adjust themselves. Each paragraph keeps a sorted list of character indexes that an insert or delete shifts (`LO/sw/source/core/bastyp/index.cxx#L231-L270`). Node indexes point at node objects, and on deletion are reassigned to a surviving node (`LO/sw/source/core/docnode/nodes.cxx#L2418-L2421`).
- Undo records store plain node and character numbers (`LO/sw/inc/undobj.hxx#L224-L245`). Those stay valid because undo is a strict stack (inference from the code). Deleted content is moved into the undo manager's own `SwNodes` array rather than copied.

### 2.10 Microsoft Word

Little is public.

- **Model.** The `.doc` format uses a piece table (`Clx` → `PlcPcd`, MS-DOC 2.4.1, https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/01d5d8c4-cf9c-4ef9-80fd-439e763cfe01). `fComplex` marks an incremental "fast save".
- **Ancestor.** Butler Lampson's *Hints for Computer System Design* (1983) describes Bravo, Word's ancestor through Charles Simonyi:
  - a piece table;
  - a per-paragraph shape cache recomputed "at edit time, in the background, or when repagination is requested";
  - a per-line display cache invalidated by edited ranges (https://bwlampson.site/33-Hints/WebPage.html).
- **Background repagination.** VBA `Options.Pagination`: "True if Microsoft Word repaginates documents in the background" (https://learn.microsoft.com/en-us/office/vba/api/word.options.pagination). Microsoft's "Word Options (Advanced)" page puts the toggle under General as available only in Draft and Outline views (https://support.microsoft.com/en-us/article/word-options-advanced-1b3d9436-bc3a-4c5d-a55f-17450e701663). That wording was confirmed only through screenshots and search snippets. In Print Layout, pagination always runs. **Unverified:** that it is synchronous for the screen and in the background for the rest.
- **Line layout** is done by LineServices, with a page/table sibling (PTS), whose interfaces "aren't documented publicly" (Murray Sargent, https://devblogs.microsoft.com/math-in-office/lineservices/).
- **Painting, scrolling, undo internals.** Nothing published. **Unverified.**

### 2.11 Browser engines: Chromium RenderingNG/cc and Firefox WebRender

Snapshots: Chromium `src` @ `8a6f624`, `CR/` = `https://chromium.googlesource.com/chromium/src/+/8a6f624f76918a24d6183e3975e67d2d49e05a07/`. Firefox @ `da311f3`, `FF/` = `https://github.com/mozilla-firefox/firefox/blob/da311f31184c0e963c201dc03b40e4be946ae31e/`.

**Chromium**

**1. Retained model**
- Blink paints into a `PaintArtifact`: display items grouped in paint chunks by property-tree state (`CR/third_party/blink/renderer/platform/graphics/paint/README.md`).
- Chunks are merged into `cc::Layer`s. Each layer is rastered into tiles: "roughly 256x256 px" for software raster (`CR/docs/how_cc_works.md#128`).

**2. Incremental work**
- Unchanged objects' display items are copied from the previous list (https://developer.chrome.com/docs/chromium/renderingng-data-structures).
- A changed paint offset is a *full* invalidation, `PaintInvalidationReason::kLayout` (`CR/third_party/blink/renderer/core/paint/object_paint_invalidator.cc#73`). Full raster invalidation covers "the old visual rect and the new visual rect" (paint README).

**3. Rendering**
- "Moving a Layer around ... will all create damage (aka screen updates) but do not create invalidations (aka raster work)" (`CR/cc/README.md#178`).
- Scrolling moves composited layers on the compositor thread with no raster (https://developer.chrome.com/docs/chromium/renderingng-architecture).
- `DamageTracker` feeds partial swap (`CR/docs/how_cc_works.md#372`).

**Inserting a line in ordinary text (one layer):**
- Every block below gets a new paint offset, so its old and new rects are invalidated and **re-rastered**.
- Nothing copies pixels down.
- Translate-only moves need the content in its own composited layer (`will-change: transform`). That costs layer memory and disables LCD text (`CR/cc/raster/lcd_text_disallowed_reason.h#17`).

**4. Pitfalls the authors name**
- Everything in one layer "would require expensive rasterization"; one layer per chunk "would quickly exhaust GPU memory" (renderingng-data-structures).
- Layer explosion from overlap; checkerboarding (https://www.chromium.org/developers/design-documents/gpu-accelerated-compositing-in-chrome/).

**WebRender**
- **Picture caching.** The scene is cut into a few slices of large tiles (`TILE_SIZE_DEFAULT` 1024×512, `FF/gfx/wr/webrender/src/tile_cache/mod.rs#L78-L83`).
- **Invalidation.** Each tile tracks its dependencies and is compared to the previous frame. A per-tile dirty rect scissors the redraw (`FF/gfx/wr/webrender/src/picture.rs#L22-L70`).
- **Scrolling.** Primitive keys subtract the scroll offset, so scrolling recomposites cached tiles (`FF/gfx/wr/webrender/src/invalidation/cached_surface.rs#L354-L363`).
- **A shifted paragraph** has a new local rect, so its tiles are redrawn on the GPU. No pixel copy.
- Glenn Watson's post on the original design: "We re-render everything each frame" until picture caching (https://mozillagfx.wordpress.com/2018/11/02/webrender-picture-caching/).

### 2.12 Scroll-blit and GPU copies

**Win32 GDI**
- `ScrollWindowEx` and `ScrollDC` scroll the existing bits and return "the region uncovered by the scrolling process" for repainting (https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-scrolldc).
- Chromium's pre-compositor software path did exactly this: `ScrollDC(hdc_, dx, dy, NULL, &r, NULL, &damaged_rect)` (https://chromium.googlesource.com/chromium/chromium/+/068885c2c5fda617e634bb73a107a0285af470ff/content/browser/renderer_host/backing_store_win.cc#172).

**DXGI `Present1`**
- `DXGI_PRESENT_PARAMETERS` carries dirty rects plus `pScrollRect`/`pScrollOffset`: "the rectangle of the previous frame from which the runtime bit-block transfers (bitblts) content" (https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/ns-dxgi1_2-dxgi_present_parameters).
- Microsoft's own example is a scroll rect, an offset of `{0,-10}`, and dirty rects for a "New line": Offlet's Enter case.
- It needs a flip-model `FLIP_SEQUENTIAL` swap chain and no MSAA, and the app must track dirty rects across buffers (https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-1-2-presentation-improvements).

**Copies within a texture**
- **wgpu/WebGPU** forbid a copy whose source and destination subresources overlap. wgpu-core's `validate_copy_within_same_texture` rejects any same-texture 2D copy (https://www.w3.org/TR/webgpu/#commands-texel-copies; https://github.com/gfx-rs/wgpu/blob/7b99c0fe50dce6ea24e3795d19297a8e69941163/wgpu-core/src/command/transfer.rs#L653-L695).
- **D3D11/D3D12** `CopySubresourceRegion`/`CopyTextureRegion` require different subresources. D3D11.1 `CopySubresourceRegion1` allows overlap only if the driver reports `CopyWithOverlap` (https://learn.microsoft.com/en-us/windows/win32/api/d3d11_1/nf-d3d11_1-id3d11devicecontext1-copysubresourceregion1).
- So a GPU "shift down" needs a second texture, or a draw that samples one texture into another.

**WARP**
- "a high speed, fully conformant software rasterizer" that JIT-compiles shaders to SIMD and spreads work over cores (https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp).
- Its published numbers are from the Windows 7 era and flagged as possibly out of date: "Low-end discrete graphics hardware is typically 4 to 5 times faster than WARP". It cites CPU memory bandwidth of ~10 GB/s against 20–100 GB/s on GPUs. On WARP, every composited or uploaded pixel is CPU work, which is why Offlet's per-pixel costs look so large.

### 2.13 Typst and Pretext

Snapshot: `typst/typst` @ `dadf1c6`. `TY/` = `https://github.com/typst/typst/blob/dadf1c6045842d44f7b7244ca9bb36f49d406afd/`.

**Typst**
- **Memoization.** Incremental compilation memoizes pure functions with tracked inputs via `comemo` (https://github.com/typst/comemo; Laurenz Mädje, "What If LaTeX Had Instant Preview?", 2022, https://laurmaedje.github.io/posts/comemo/).
- **Parsing.** The incremental reparser does "Refresh the given syntax node with as little parsing as possible" (`TY/crates/typst-syntax/src/reparser.rs#L8-L15`). Node-numbered spans keep identities stable when offsets shift.
- **Paragraph layout** is cached by element, styles and region size, **not vertical position** (`layout_par_impl`, `TY/crates/typst-layout/src/inline/mod.rs#L72-L88`). Locations are designed to be "as stable as possible across document edits" (`TY/crates/typst-library/src/introspection/locator.rs#L49-L72`).
- **Output.** The CLI re-exports only pages whose hash changed. "If a new frame is inserted, this will invalidate the rest of the cache" (`TY/crates/typst-cli/src/compile.rs#L690-L720`).
- Typst reuses layout results, never pixels. The typst.app web preview is closed source, so how it draws is **Unverified**.

**Pretext**
- `chenglou/pretext` is a TypeScript text measurement and layout library (https://github.com/chenglou/pretext/blob/6ed1edd294698374ab2fb0d3eb36276527084879/README.md).
- `prepare()` measures segments once, and `layout()` is "pure arithmetic over cached widths". For editing: "re-prepare only the one an edit touches". It does not render.

### Comparison: what happens after Enter in a long document

| Editor | Document model | What is re-laid out | What is redrawn |
|---|---|---|---|
| Lexical | Key→node map, copy-on-write | Split paragraph plus one new one; O(n) map clones | Browser repaints moved region; DOM reused |
| ProseMirror | Immutable tree, shared nodes | O(top-level) compare; one split | Browser repaints; DOM reused |
| CodeMirror 6 | Immutable B-tree of lines | Two lines; heights are sums | Two line tiles; browser repaints moved region |
| VS Code (DOM) | Piece tree | Changed lines' wrapping; tops computed | One line rendered, one added; `style.top` writes |
| VS Code (editor-view) | Same | Same | Changed bands; moved bands **Unverified** |
| Zed | SumTree rope + CRDT | Two rows rewrapped; rows below by summary | Whole window on GPU; shaping reused |
| Xi | Rope + CRDT | Edited paragraph; lines below are `copy` ops | Front end redraws visible lines |
| Writer | Node array + frame tree | Split frames reformatted; frames below `MakePos` only; other pages in idle | Caret line to bottom of visible page, CPU |
| Chromium | DOM + display list | Layout of moved blocks | Re-raster old+new rects (one layer) |
| WebRender | Display list + tiles | Same | GPU redraw of dirty tiles |
| Google Docs | OT revision log | **Unverified** | **Unverified** |
| **Offlet Word** | BetterOffice (Yrs) | One page from edited block down; other pages shifted | ~550k px CPU raster + texture patch + composite |

---

## 3. What this means for Offlet

### 3.1 Word view: Enter/Backspace and the first key after a scroll

Ranked by value for effort. Each option says what it changes, the expected gain, the risks, who does it that way, and what is verified versus inferred.

| # | Option | Where | Size | Fixes |
|---|---|---|---|---|
| 1 | `patch` works after a pan | zgx | small | first key after scroll |
| 2 | Each paragraph its own canvas (branch `docx-lag-paint-layers`) | Offlet | medium, prototyped | raster and upload of moved text |
| 3 | "Content shifted" as a GPU copy, reusing zgx's scroll copy | zgx + small Offlet hint | large | raster, upload and most compositing of moved text |
| 4 | Pages inside a real zgx scroll view | Offlet (+ zgx check) | medium-large | first key after scroll, cheaper scrolling |
| 5 | Glyph runs from a glyph atlas instead of path fills | zgx API + Offlet | large | per-pixel raster cost everywhere |
| — | Tiles; viewport-only raster | — | — | not a fix for Enter (see below) |

**Before any of these: measure where the ~270 ms goes.** This is cheap. #100 attributes the time to "WARP drawing the 553k pixels" without splitting texture upload from compositing. Options 2 and 3 remove different parts, so the split decides between them. zgx's devtools (`zgx inspect frames`, which already explains why a scroll repaints, `ZGX/zgx-gpu/src/lib.rs#L13725`) and its present log are where to look. The numbers so far come from GitHub runners under WARP. They have never been measured on a real GPU or in the real window (#98, #100: "Not checked").

#### Option 1: let zgx patch a canvas that was panned (first key after a scroll)

- **What changes.** In `CanvasCache::patch` (`ZGX/zgx-gpu/src/canvas.rs#L1380-L1452`), accept a view that differs from `entry.view` only by a pan at the same scale. A pan already keeps the raster and places it by whole device pixels (`get_panned`, `#L1035-L1054`), so the kept pixels are still valid under `entry.view`. Compute `part` and call `rasterize_region` under `entry.view` rather than the new view, and check that the part lies inside the kept region. Leave everything else as it is.
- **Expected gain.** The first key after a scroll costs what any key costs (~33 ms for a letter under WARP per #100) instead of ~1.2 s. Verified: the refusal at `#L1400` and the pan behaviour. Inferred: that nothing else, such as scene damage, still widens it. #100 measured whole-window damage on that frame; re-check with `zgx inspect frames` after the fix.
- **Risks.**
  - A page panned *past* its raster is promoted to tiles (`#L1055-L1058`). The tile path detects changes with `changed_region`, which needs a canvas built from `parts` (`ZGX/zgx-gpu/src/canvas/tiles.rs#L322-L364`). Offlet's page canvases have no parts, so a change to a tiled page still repaints its visible tiles (inferred).
  - Fix: build the page canvas by `Canvas::extend`ing one canvas per paragraph (`ZGX/zgx/src/canvas.rs#L1244-L1308`). That would also let tiles skip unchanged paragraphs.
- **Who does it this way.** Keeping cached content in content coordinates, so a scroll doesn't invalidate it, is how WebRender anchors tiles to the scroll root and subtracts the scroll offset from primitive keys (§2.11). Chromium does the same with tiles in layer space.

#### Option 2: draw each paragraph as its own canvas, so moved paragraphs keep their pixels

- **What changes.** It's already prototyped. Branch `docx-lag-paint-layers` (`6664509`):
  - splits a page into a `Sheet` layer (paper, borders, watermark, header, footer), one `Body(GroupKey)` canvas per block group keyed by `block_key`/`para_id`, and a `Cover` layer (notes, front borders);
  - paints each group in its own coordinates (`top` subtracted) and positions it with `CanvasView { y: … + (frame.y + top) * zoom }` (`git diff main...origin/docx-lag-paint-layers -- src/docx/paint.rs src/docx/pages.rs`).

  After Enter, paragraphs below have the same commands but a new `top`. zgx then treats them as panned canvases and moves their rasters without rasterizing or uploading.
- **Expected gain.** It removes the CPU raster and the texture upload of everything below the edit. What remains is the edited and new paragraph's raster plus **compositing the damaged area**: the old and new rects of every moved canvas, so roughly the same 550k px.
  - On a real GPU that compositing is small (inferred).
  - Under WARP, the gain depends on the upload/composite split. If upload is ~80–110 ms of the ~270 (the proportion from #98), Enter might drop from ~330 to ~200 ms under WARP. That number is **inferred, not measured**.
  - #96 measured this branch before #98 and #100 and saw no change. At that point every frame damaged the whole window and every key copied every page's layout, so that result says nothing about it now.
- **Risks.**
  - **Layer count.** A page has maybe 20–60 paragraphs, and each is a canvas node with its own raster entry. Chromium warns that one layer per chunk "would quickly exhaust GPU memory", and WebRender caps its slices at 8. Merge runs of short paragraphs into bands if needed.
  - **Fractional moves.** A pan places rasters in whole device pixels, so a paragraph moved by a fractional amount sits up to ½ px away from where a fresh raster would put it. Snap group tops to device pixels, or re-raster moved groups once things settle. Chromium disables LCD text for `kNonIntegralTranslation` for the same reason. Offlet's glyphs are grayscale path fills, so there are no LCD concerns.
  - **Things that span groups.** Table borders are handled, because a table is one `block_key`. Floating shapes anchored in one paragraph but drawn over others need to stay in `Sheet`/`Cover` or travel with their anchor's group. The z-order of behind-text images also matters. **Unverified:** how the branch handles anchored floats.
  - **Group identity.** Keys are `(block_key or para_id, occurrence)`. A split paragraph gets a new key for one half, which is correct.
- **Who does it this way.**
  - VS Code keeps one object per line and only rewrites `style.top` for moved lines (§2.4).
  - CodeMirror rebuilds only touched line tiles (§2.3).
  - Lexical and ProseMirror reuse per-node DOM (§2.1, §2.2).
  - Chromium's composited layers move without raster (§2.11).
  - Writer applies the same "moved, not changed" rule to layout, but repaints moved frames (§2.9).

#### Option 3: treat "the text below moved down" as a scroll, and copy it on the GPU

- **What changes.** zgx already scroll-blits, but only for scroll views. When a scroll node's offset changes by whole pixels, the renderer copies the previous frame's pixels with a shift (`copy_offset.wgsl`: "a surface catching up with the shown one (no shift) or a scroll's move") and repaints only the exposed strip (`scroll_copies`, `ZGX/zgx-gpu/src/lib.rs#L13629-L13740`; blockers in `CopyBlocker`, `#L1020-L1060`).
  - zgx also presents through its own flip-sequential swap chain with `Present1` dirty rects (`ZGX/zgx-gpu/src/dxgi_present.rs` module doc; `pScrollRect` is passed as null at `#L426`).
  - The change: let a canvas report "commands from index *k* on are the old ones translated by `(0, dy)`". Offlet could pass this as a hint, since the engine knows `step` and where the reflowed fragments start (`src/docx/engine.rs:970-991`), or zgx could detect it in `changed_from`. The scene would then record a move like a `ScrollMove`, clipped to the page body, so the frame copies those pixels instead of redrawing them.
  - Optionally, also pass `pScrollRect`/`pScrollOffset` to `Present1`, so the compositor knows it is a scroll. This is Microsoft's "New line" example (§2.12).
- **Expected gain.** Removes the raster, the upload and the multi-layer compositing of the moved region. That leaves one shifted copy pass plus the edited lines. Under WARP that copy is still per-pixel CPU work, but a single `textureLoad` per pixel rather than every layer over that area. No measured number exists.
- **Risks.**
  - It's the biggest zgx change here, and correctness is delicate. The moved region must exclude everything that doesn't move: the footer, footnotes at the page bottom, floats anchored above the edit, and the selection and caret overlays, which are separate nodes and repaint anyway.
  - Content pushed past the body's bottom must be dropped, because the page rebuild puts it on the next page.
  - zgx's copy rules (`CopyBlocker`: nothing between items, nothing reading the backdrop, whole-pixel moves) would need the same care here. Fractional `dy` at the current zoom falls back to a repaint.
  - wgpu forbids same-texture copies, so the copy must go between swap buffers or retained-frame textures, as zgx's scroll copy already does.
- **Who does it this way.** Win32 `ScrollDC` and old Chromium's `BackingStore` scroll; DXGI's documented "New line" example; VS Code's minimap, which copies unchanged pixel rows from the previous frame. Neither browser engine does it for layout moves (§2.11). That is Offlet's opportunity, because its redraws are unusually expensive, and also a sign it's uncharted.

#### Option 4: put the pages in a real zgx scroll view

- **What changes.** Lay pages out at document coordinates inside a zgx scroll container, so scrolling moves the container rather than every page canvas's `CanvasView`.
  - `origin()`/`CanvasView` and the highlight, caret and IME-proxy positioning in `src/docx/pages.rs` (`:338-341`, `:516-563`, `:619-633`) would then use content coordinates.
  - Visible-page virtualization (`keyed` over `visible()`) stays.
- **Expected gain.**
  - Scrolling uses zgx's existing scroll copy: copy the old pixels and draw the exposed strip.
  - Page canvases' views stop changing on scroll, so option 1's problem disappears by construction.
- **Risks.**
  - Zoom: the canvases currently get `scale` through `CanvasView`.
  - Pages wider than the window, which scroll horizontally.
  - **Unverified:** whether zgx re-rasterizes a canvas whose visible part changes inside a scroll view. Check with `zgx inspect frames`.
  - It touches much of `pages.rs`.
- **Who does it this way.** Chromium compositor-thread scrolling, WebRender tiles anchored to the scroll root, Writer's `Window::Scroll` blit, and VS Code's overscan canvas moved by a CSS transform.

#### Option 5: draw glyph runs from a glyph atlas

- **What changes.** Today every glyph is a path fill rasterized by tiny-skia (`src/docx/paint.rs:213-235`). A zgx API that draws positioned glyph runs, with `(font, glyph, size, subpixel x)` bitmaps cached in an atlas, would make every repaint cheaper. That includes the edited lines and anything options 2 and 3 don't cover. `docx-findings.md` already notes zgx has no positioned-glyph-run API.
- **Expected gain.**
  - It reduces CPU raster time per dirty pixel. Under WARP that isn't the bottleneck: the CPU side of an Enter frame is 22 ms (#100).
  - On a real GPU, if glyphs were drawn as atlas sprites on the GPU, as Zed and VS Code do, a full-page redraw becomes cheap enough to stop mattering (inferred).
- **Risks.** A large zgx change, plus exact-match concerns against BetterOffice's raster (`paint.rs` test `a_painted_page_matches_betteroffice_own_raster`).
- **Who does it this way.** Zed (GPU atlas with subpixel variants), VS Code's editor-view and xterm.js (atlas per window), WebRender (glyph rasterization "has always been cached").

#### Not a fix for Enter: tiles and viewport-only raster

- **Viewport-only raster is already in place.** Only visible pages are mounted (`src/docx/pages.rs:343-346`), and zgx rasterizes only what shows of each page canvas (`get_panned`).
- **Tiles exist too.** zgx moves panned-past canvases to 256 px tiles made off the frame (`ZGX/zgx-gpu/src/canvas/tiles.rs#L1-L44`). But a line inserted near the top invalidates every tile below it, exactly as in Chromium and WebRender (§2.11).
- Tiles bound the cost of a change per tile and make scrolling smooth; they don't make moved text free.

#### The engine side, for completeness

Offlet already follows Writer's split: patch the visible page now, run the full layout at the pause (#92). Two gaps remain, both verified from the PR text:

- **The full layout at the pause takes ~1.9 s on the engine thread**, and a key pressed during it waits (#92). Writer's idle layout stops on any input (`layact.cxx#L90-L100`, the LOK `anyInput` fix from 963 ms to 14 ms). BetterOffice's `layout_document_with_regions_retained` is one call. **Unverified:** whether it can be chunked or interrupted. If not, that is a BetterOffice request.
- **Overflow shows on the next page only after the pause** (#92). Writer formats the first content of the next page even in the synchronous pass, to catch page-number changes (`IsShortCut`, `layact.cxx#L1059-L1160`). Offlet could do the same for the one overflowing paragraph.

### 3.2 The first key after picking a new font (~2 s full relayout)

Verified cause: §0, "Why a new font costs ~2 s".

| # | Option | What changes | Expected gain | Risks | Who does it |
|---|---|---|---|---|---|
| F1 | **Patch now, relayout at the pause** (as #92 does for Enter) | Register the new face. Re-measure only the edited paragraphs with the new chains (`measure_block` with the updated `MeasurementConfig`, as `repaint` already does at `engine.rs:955`), rebuild the visible page, and defer `relayout_with_new_faces` to the pause. | The font pick shows at Enter-like engine cost (tens of ms) instead of ~2 s. The 2 s moves to the pause. | The page shown is provisional until the pause: later pages don't reflow yet. Keys during the 2 s pass still wait. Needs a check that `measure_block` accepts chains the retained session hasn't seen. **Unverified.** | Writer: visible pages synchronously, the rest in `SwLayIdle`. Word: background repagination. Bravo: shape cache recomputed "in the background". |
| F2 | **Stable font set** | Include chains for likely fonts (the document's styles and theme fonts, plus recently used ones) in the first layout's `fontChains`, so picking one doesn't change the map. | No full relayout for those fonts. | Slower open and more memory from loading faces up front. **Unverified:** whether BetterOffice accepts chain entries no block uses, and whether the fingerprint stays equal. Doesn't help a font outside the set. | None directly. Zed's and Typst's caches are keyed by font per line or paragraph, so adding a font invalidates nothing. |
| F3 | **Fix in BetterOffice** | Drop the font-chain identity from the measurement fingerprint (`DE/engine.rs:7931-7937`) and rely on the per-block `FontChainDependencies::matches` checks that already exist (`:10550-10572`, `:10726`), so only blocks that use a changed chain are re-measured. | A new font re-measures only the paragraphs that use it. This is the general fix. | Needs BetterOffice maintainers. The dependency tracking must be complete, or a stale measurement will show. | Typst: paragraph layout keyed by content, styles and width. Writer: a font change on a paragraph invalidates that frame's size only (§2.9). |

Recommendation: F1 now, because it reuses Offlet's own #92 machinery. Raise F3 upstream. F2 only if F1's provisional page proves confusing.

### 3.3 Markdown editor

Verified: rendering is already incremental (`restyle_lines`), but parsing and diffing are O(document) per key (§0, "The Markdown path").

| # | Option | What changes | Expected gain | Risks | Who does it |
|---|---|---|---|---|---|
| M1 | **Measure first** | Time a keystroke on files of 100 KB, 1 MB and 5 MB (the raw-mode limit is 5 MB, `src/markdown/view.rs:30`). | Tells you whether M2 and M3 are worth doing. | None. | — |
| M2 | **Reparse only the edited blocks** | Have `reparse()` start at the edited block's start and stop at the first later block boundary where the new parse matches the old one. Shift the source ranges of the blocks after it. Fall back to a full parse when the edit touches a fence, a list or quote marker, a setext underline or a reference definition. | O(edited block) per key instead of O(file). | CommonMark constructs that reach far: an opened fence changes everything after it, plus lazy continuation lines and reference links. The fallback must be conservative. | Typst's incremental reparser; Xi re-wraps only the edited paragraph; Zed and CodeMirror patch only the changed rows (§2.13, §2.6, §2.5, §2.3). |
| M3 | **Pass the edit, not the whole text** | If zgx's `text_area` can report the replaced range, use it instead of `common_prefix`/`common_suffix` over the whole document (`src/markdown/editor.rs:153-162`, `view.rs:741-748`). **Unverified** whether zgx exposes such a callback; a small zgx addition otherwise. | Removes two whole-document scans per key. | Small. | CodeMirror `ChangeSet`, VS Code `IModelContentChange`, Xi `Delta`. |
| M4 | **Index the tables and images** | Keep the list of table and image blocks, and have `place()` iterate only those instead of all blocks on every draw (`view.rs:504-533`). | Removes an O(blocks) walk per frame. | Trivial. | — |

Keep the current design (raw text as the source of truth, per-line styling). It matches the raw-text family in `markdown-findings.md`, and CodeMirror's decorations mapping through changes is the same idea.

### 3.4 Verified versus inferred, in one place

**Verified (read in source or PRs):**
- Offlet's page-per-canvas painting, glyphs as path fills, and scrolling through `CanvasView`.
- zgx's prefix/suffix diff, `patch` refusing on a view change or a part over half the region, tiles needing `parts`, scroll copies only for scroll views, and `Present1` with dirty rects but no scroll rect.
- BetterOffice's font fingerprint gate and its per-block dependency checks.
- The Markdown whole-document reparse and diffs.
- The WIP branch's layer split, and that #96 measured it before #98 and #100.

**Inferred (marked in place):**
- The gain figures for options 1–5 and F1–F2. In particular, the "~330 → ~200 ms" for option 2 under WARP is a proportion taken from #98, not a measurement.
- How the ~270 ms under WARP splits between upload and compositing.
- Whether zgx re-rasterizes canvases inside a scroll view.
- Whether BetterOffice tolerates unused font chains or interruptible layout.
- How costly the Markdown per-key work is on large files.

**Not measured anywhere yet:** a real GPU, the real window rather than the offscreen renderer, and the user's own machine (#98, #100).
