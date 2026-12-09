# Offlet Markdown: findings for the spec

Research date: 2026-12-09. Sources: Offlet at `C:\Users\ADMIN\Desktop\nguyenvu\offlet` (HEAD `1216767`), zgx 0.2.1 / zgx-desktop 0.2.1 / zgx-gpu 0.2.1 sources in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`, and primary web sources (cited inline with URLs). Nothing was compiled or run. Every zgx claim below is from reading source and tests, so "works" means "the source and its tests say so". Where I could not verify something from source or a primary document, it is marked **unverified**.

Path shorthand: `zgx/` = `zgx-0.2.1/`, `zgxd/` = `zgx-desktop-0.2.1/`, `zgpu/` = `zgx-gpu-0.2.1/`.

---

## 0. Verdict on the proposed direction

| Part of the direction | Verdict | Why |
|---|---|---|
| The file's text is the source of truth; Offlet never reformats | **Keep.** | Every editor built on a document model with a serializer (Typora, MarkText/muya, Milkdown, Tiptap, ProseMirror) rewrites some markdown on save (section 1). Obsidian, Zettlr, VS Code and iA Writer edit the raw text and never do. zgx's editor is a plain-text editor with styling hooks, so it fits this model directly. One catch: zgx turns CRLF and CR into LF when it loads text (`zgx/src/widgets.rs:10635 normalize_text`, proved by `zgx/tests/editor_model_normalization.rs`). So Offlet has to remember the file's line endings and BOM and put them back when it saves (section 4.3). |
| A GitHub-style reading view | **Keep, and build it first.** | zgx's `rich_text`/`text_span` already does everything inline that's needed: sizes, weights, italics, mono, code chips, underlines and strikes, and clickable links with an `href` guard. Blocks are just compose views. The zgx-desktop example `zeron_view.rs` already renders headings, lists, quotes, code blocks and tables this way. |
| Obsidian-style live preview as the main editing mode | **Change the order: build it second.** | zgx 0.2.1 has most of the pieces. Its own doc comments say they're for "a Markdown composer" and "a note's heading". But four things live preview needs are missing (section 2b): (1) the line highlighter isn't told the line index or where the caret is; (2) there's no "hide this range" primitive; (3) inline pictures can only be SVG, not raster images; (4) there's no way to put a block widget (an image or table) between lines. Many of the pieces that do exist are `#[doc(hidden)]` and may change without notice in 0.2.x. |
| A plain source mode as a fallback | **Merge it into one editor.** | "Source" should be the same `text_area` with the markdown styling switched off (`set_span_highlighter(None)`). That costs almost nothing and also serves as the fast path for very large files. |

**Recommendation:** v1 ships **Read** (rendered) and **Edit** modes. Edit is a *styled source* editor: headings are larger, emphasis, code and links are styled, quote bars and code-block washes are drawn, and the markdown syntax stays visible but dimmed. This is Obsidian's "Source mode" or Zettlr's default look, and zgx supports it today with public APIs plus a few hidden ones. **Live preview** comes in v2 as a toggle inside Edit, once a spike (ticket T0) confirms the workarounds or zgx adds the four missing pieces (ticket T9).

---

## 1. How the main markdown editors work

Full evidence, with a URL for every claim: `%TEMP%\offlet-spec\research-web.md`, Part A. Condensed:

| Editor | Source of truth | How editing works | Round-trip fidelity (open + save, no edits) | Primary source |
|---|---|---|---|---|
| **Obsidian** | Raw `.md` text (the CodeMirror 6 document) | **Live Preview** = CM6 plus decorations over the raw text: `mark` styles, `replace` hides or swaps in a widget, `widget` inserts, `line` styles lines. Syntax is removed from the DOM away from the cursor. **Source mode** = the same editor without the hiding. **Reading view** = a separate Markdown→HTML render that plugins extend with "post processors". | Lossless in practice: only typed bytes change. This follows from the raw-text model; there is no first-party "never reformats" statement. | https://docs.obsidian.md/Plugins/Editor/Editor+extensions ; https://docs.obsidian.md/Plugins/Editor/Decorations ; https://docs.obsidian.md/Plugins/Editor/Markdown+post+processing |
| **Zettlr** | Raw text (CM6) | One CM6 ViewPlugin per construct (`render-emphasis.ts`, `render-images.ts`, `render-tasks.ts`, …) using `Decoration.replace` and `WidgetType`. GPL-3.0, so don't copy code. | Lossless (raw-text model) | https://github.com/Zettlr/Zettlr/tree/develop/source/common/modules/markdown-editor/renderers |
| **Typora** (closed) | Internal DOM/AST; the file is regenerated on save | WYSIWYG "hybrid" contenteditable, plus a Source Code mode | "Loose" parse, saved "in its original styles" (developer, 2017), but auto-prettified tables and renumbered lists until about 2018. Export goes through an AST and pandoc and turns reference links inline. | https://github.com/typora/typora-issues/issues/369 , /1316 , /1189 ; https://support.typora.io/Markdown-Export/ |
| **MarkText (muya)** | Block tree ("state") | contenteditable blocks; `markdownToState` → edit → `stateToMarkdown` | **Normalizes by design.** The maintainer's issue #2189 (open since 2020) says "we don't know the formatting of the original document and apply the default style". It adds blank lines (#5043), renumbered ordered lists (PR #4776) and turned tight lists loose (#5861). | https://github.com/marktext/marktext/issues/2189 |
| **Notion** | A block database, not a file | Blocks, with Markdown *input shortcuts* (`**`, `#`+space, `[]`) | Import and export are lossy: callouts become HTML, databases become CSV, and re-importing an export doesn't rebuild the workspace | https://www.notion.com/help/export-your-content ; https://developers.notion.com/docs/working-with-page-content |
| **ProseMirror + prosemirror-markdown** | Document tree (schema) | markdown-it tokens → tree; `MarkdownSerializer` writes text back | **Normalizes:** `*` bullets, `*` emphasis, `**` strong, links always inline (reference definitions lost), soft breaks parsed as spaces (hard wraps lost), lists loose by default | https://github.com/ProseMirror/prosemirror-markdown (`src/to_markdown.ts`, `src/from_markdown.ts`) |
| **Milkdown** | ProseMirror tree via remark (mdast) | remark-parse in, remark-stringify out | **Normalizes:** `- a`→`* a`, padded tables, setext→ATX, reference links→inline. PRs #2557 and #2560 (merged 2026-12-01) add an *opt-in, off by default* `preserveSourceCtx`. | https://github.com/Milkdown/milkdown/pull/2557 |
| **Tiptap** (`Markdown` extension, Beta) | Tiptap/ProseMirror JSON | MarkedJS lexer → per-extension parse and render handlers | Not lossless. The docs warn of "edge cases", lost comments, and one child node per table cell. | https://tiptap.dev/docs/editor/markdown |

Notes:
- **There are two families.** (1) Raw-text editors (Obsidian, Zettlr; also VS Code and iA Writer) need only a parser that reports **source ranges**; rendering is decoration. They are lossless by construction. (2) Tree editors (Typora, MarkText, ProseMirror, Milkdown, Tiptap) need a serializer, and every one of them has a documented record of rewriting users' files. The fixes are recent, partial, or opt-in. Offlet's "text is the source of truth" rule puts it in family 1, which is right.
- CodeMirror 6 primitives that Obsidian-style live preview depends on (https://codemirror.net/docs/ref/#view.Decoration):
  - `Decoration.replace` (hide a range, or swap in a widget; `block: true` allowed)
  - `Decoration.widget({block: true})` (a widget between lines)
  - `WidgetType.eq` / `ignoreEvent`
  - `EditorView.atomicRanges` (the caret skips a range)
  - Only decorations provided directly (from a StateField) may add block widgets or replace line breaks. Rendered tables and images therefore come from document-level state, not from a per-line plugin.

  Section 2b maps each of these to zgx. The per-line limit in CodeMirror is the same as the limit of zgx's per-line highlighter.

---

## 2. What zgx 0.2.1 can do today

### 2a. Reading view

**Inline typography: `zgx/src/compose_rich.rs` (public API)**

| Need | zgx today | Where |
|---|---|---|
| Paragraph of styled runs | `rich_text().child(text_span(..))` or `rich_text_signal(|| Vec<TextSpan>)`, laid out and painted as one paragraph | compose_rich.rs:230 `text_span`, :498 `rich_text` |
| Heading sizes and weights | `TextSpan::text_size`, `font_weight`, `font_bold`, `line_height`, or the same on the paragraph view | :407, :454, :469, :480 |
| Emphasis and strikethrough | `italic(bool)`, `strikethrough(Decoration)` | :461, :397 |
| Inline code | `font_family(Monospace)` + `background` + `padding(x,y)` + `radius`, drawn as a chip that hugs the text | :447, :376, :270, :293 |
| Links with a click handler | `on_click`, `on_click_with(Modifiers)`, `on_click_handled(-> bool)`. Returning `true` stops `href` from opening, so the app can ask first. `href(url)` opens only `http`, `https` and `mailto` (`opens()`, :752) and gets an Open Link / Copy Link context menu (:569). Links are keyboard-focusable and have hover styles (`SpanHover`, :223). An app can also provide a `LinkGuard(Rc<dyn Fn(&str)->bool>)` that is asked before any link opens. | compose_rich.rs:306-373; `zgx/src/platform.rs:379` |
| Inline icons and boxes | `SpanIcon` (SVG), `InlineBox`/`INLINE_BOX_CHAR` (an atomic box in the line; the paragraph's code positions a node in it) | compose_rich.rs:127; rich_text.rs:200-299 |
| Selection and copy | `View::selectable(true)` on a container: one selection spans all of its text nodes in document order. Double-click selects a word, triple-click a paragraph, and Ctrl+A / Ctrl+C work. | `zgx/src/compose.rs:2236-2245` |
| Find | Built-in find-in-page (Ctrl+F bar) searches all text the window shows, including unmounted virtual-list rows | `zgx/src/find.rs:1-15` |

**Block layout: nothing markdown-specific.** `rich_text` is "display-only inline typography" ("only typography is supported; layout belongs to the paragraph", compose_rich.rs:149). Lists, quotes, tables, code blocks, rules and images are ordinary compose views: `column`/`row`/`div` with `border_edges`, `rounded`, `bg`; `scroll_x` for wide code; `image(label, Arc<ImageData>)` and `async_image(label, ImageCache, key, fetch, loading, error)` with a reserved box so nothing jumps (`compose.rs:3433, 3443`); and `variable_virtual_list` / `measured_virtual_list` for long documents (`compose_variable.rs:157-207`). Image decoding is already linked into Offlet: `zgx_gpu::assets::decode_image` handles PNG, JPEG, GIF and WebP with a 64 MiB / 8192 px cap (`zgpu/src/assets.rs:250-336`), and `decode_svg` uses resvg with external hrefs disabled (`:356, :436`). Offlet already calls it in `src/pptx/deck.rs:48`, and zgx-gpu's default features (svg, png, jpeg, gif, webp) are on. **Images in the reading view add no binary size.**

So all the reading-view items you asked about (headings, inline code, links with click handlers, lists, quotes, tables, images, code blocks) can be built with public zgx APIs. None of them comes ready-made.

**How the zgx-desktop example renders markdown**

- `zgxd/examples/support/zeron_markdown.rs` is a hand-written, line-based parser for streamed agent replies. `parse()` (:140) produces `Block::{Para, Heading, Item{depth, marker, task}, Quote, Code{lang, closed}, Table{aligns, header, rows}, Rule}` (:24). `inline()` (:352) splits a run into `Piece{style: Plain|Bold|Italic|BoldItalic|Strike|Code|Link}`. Every piece keeps its **source byte offset**, and the test `runs_map_back_to_source` (:716) checks it. Also included: a toy keyword highlighter `highlight()` (:541; one shared keyword list for Rust, JS, Python, Go and shell) and an LCS `line_diff`.
  - It is **not** CommonMark. There are no images, setext headings, indented code, reference links, footnotes, HTML, autolinks or escapes. Headings are clamped to level 4 (`hashes.min(4)`, :224). List depth is `indent / 2`. Blockquotes are one line each and don't nest. Emphasis uses heuristics (`*` must follow a non-alphanumeric character). Links show only their text, and the URL is thrown away.
- `zgxd/examples/support/zeron_view.rs` is the renderer. `markdown()` (:964) re-parses in an effect and keys a view per block on `(index, kind)`. `md_block()` (:1012) maps each block to views:
  - headings: `rich_text_signal` at 19/16/15/14 px, weight 600 (:1043-1060)
  - list items: a row with an 18 px marker column (a dot or "N.") and a wrapping body; task items print `[ ] ` / `[x] ` as literal text (:1061-1114)
  - quotes: a left border and a tinted background (:1115-1143)
  - code blocks: a framed column with a language label, a copy button (arboard), a wrap toggle and a `scroll_x` body (:1184-1373)
  - tables: rows of flex-grown cells weighted by text length, aligned with `justify_*` (:1381-1497)
  - inline styles map to spans in `styled_span` (:899-928); links are underlined but **not clickable**
  - `estimate()` (:183-262) gives per-block height estimates for a virtual list
- `zgxd/examples/support/transcript.rs` isn't a markdown renderer. It's a streaming-fade demo with a three-style tokenizer (`tokenize`, :1204: plain, `**bold**`, `` `code` ``).
- Licence: zgx-desktop is MIT (`zgxd/Cargo.toml`), so the code can be copied into Offlet (Apache-2.0) as long as the MIT notice is kept.

**Can Offlet reuse it?** Reuse the **view layer's patterns**: the block-to-view mapping, the code-block chrome, the table-as-flex-rows layout, height estimates for a virtual list, and spans for inline styles. Don't reuse the **parser**. Replace it with a CommonMark/GFM parser that reports source offsets (pulldown-cmark, section 3), so the reading view matches GitHub and can map every element back to a source line (needed to keep your place when switching Read and Edit, and for task-checkbox toggling). Also drop the streaming "veil" code, and add what the example lacks: images, nested quotes and lists, clickable links, footnotes, and HTML shown as literal text.

### 2b. Live-preview editing in the zgx text editor

**What exists** (editor = `text_area` / `text_area_value`; handle = `EditorHandle`):

| Capability | API | Status |
|---|---|---|
| Per-line styled spans | `View::span_highlighter(Fn(&str, u32) -> (LineSpans, u32))` (`compose.rs:2050`); `EditorHandle::set_span_highlighter` (`widgets.rs:1897`). `LineSpans = Vec<(Range<usize>, SpanStyle)>` (`editor_lines.rs:496`). The `u32` is state carried from line to line (for example "inside a fenced block"). | public |
| Span looks | `SpanStyle::{color, weight, italic, strike, background, underline}` (`editor_lines.rs:53-113`). A weight or italic re-shapes the line, so carets, hit-testing and wrapping follow what is shown (`zgx/tests/editor_spans.rs:119`). Overlapping spans merge (`:147`). Offlet already uses this in the formula bar (`src/ui.rs:443`, `src/xlsx/entry.rs:250`). | public |
| **Per-span font size (headings)** | `SpanStyle::size(f32)`, `line_height(f32)`, `mono()`, `chip(padding, radius)` (`editor_lines.rs:114-138`). Lines with a size are stored with their own heights (`tall`, :870-873). | `#[doc(hidden)]` |
| Room around a line | `View::line_insets(Fn(index, &str, state) -> LineInset)` (`compose.rs:2062`). `LineInset{left, above, below, hidden, scroll_group, nowrap}` (`editor_lines.rs:312-376`) covers list indents, space above headings, hiding whole lines, and code blocks that scroll sideways without wrapping (`zgx/tests/editor_scroll_groups.rs`, `group_scrollbar` at `compose.rs:2085`). | `#[doc(hidden)]` |
| Shapes beside a line | `View::line_marks(Fn(index, &str, state) -> Vec<LineMark>)` (`compose.rs:2074`). `LineMark{x, y, width, height, fill, radius, border, label, mono, tabular, over_text, pinned}` (`editor_lines.rs:416`): bullets, ordered numbers, quote rules, code-block washes, horizontal rules. Shapes and a text label only. | `#[doc(hidden)]` |
| Replace a range with a picture | `SpanStyle::inline_svg(id)` with `EditorHandle::inline_svg(Arc<SvgData>, [w, h, descent] in em)` (`widgets.rs:2155`). Over normal text, "the span's text one box, its text kept for copy and search" (`editor_lines.rs:706-775`; `zgx/tests/editor_atom_svg.rs:181`). | `#[doc(hidden)]` |
| Atomic ranges | `Atom` (`text_edit.rs:170-207`): the caret never goes inside, one Backspace deletes it whole, selections snap to its edges. `AtomStyle::svg` shows an atom as a picture that is **one caret step** (`editor_atom_style.rs:28-30`; `zgx/tests/editor_atom_svg.rs:118`). Also `on_atom_press`, `on_atom_hover` (`compose.rs:2160, 2176`) and `set_atoms`/`insert_atom`/`atom_at`. | mostly public; `AtomStyle` hidden |
| Geometry for overlays | `range_boxes(range)` in window points (`widgets.rs:2183`), `offset_at(x, y)` (:2580), `on_drawn` (:2223), `scroll_offset`/`set_scroll_offset`, `scroll_to_line` (:2298), `on_caret(Caret{line, column, anchor, focus})` (:2096, :1209) | public, some hidden |
| Caret between block widgets | `set_gaps` gap cursor, documented as "between two tables, an image and a rule", like ProseMirror (`widgets.rs:1307-1345`; `editor_gap.rs`) | `#[doc(hidden)]` |
| Caret inside/outside a span edge | `set_caret_edges` (`widgets.rs:1274-1288`; `editor_edge.rs`) | `#[doc(hidden)]` |
| Other | `current_line` colour, `decorations` (search hits), `underlines`, `tab_indent`, `line_numbers`, spellcheck (`editor_spell.rs`), system autocorrect and smart punctuation (`editor_autocorrect.rs`). Autocorrect and smart punctuation are **off by default** (`compose.rs:1995-2004`) and must stay off for markdown, because they would turn `"` and `--` in the source into curly quotes and dashes. | public |

The zgx team evidently uses these to build a notes editor, which is why they exist. But **every block-level primitive is `#[doc(hidden)]`**, so it may change in any 0.2.x release. If Offlet relies on them, pin `zgx = "=0.2.1"` (and zgx-desktop/zgx-gpu) or agree the API with the zgx maintainers (zgx is at github.com/zeronsh/zgx).

**What's missing for Obsidian-style live preview, and what to do about each**

1. **The highlighter doesn't know the line index or the caret.** `SpanHighlighter = Rc<dyn Fn(&str, u32) -> (LineSpans, u32)>` (`editor_lines.rs:500`), and results are cached by `(line text, incoming state)` (`colored`, :884-885). Two consequences:
   - **Revealing syntax on the caret's line.** The closure can compare against the caret line's text, kept in a `Cell` updated by `on_caret`, and then call `EditorHandle::rehighlight()` (`widgets.rs:2062`) when the caret changes line. But `rehighlight` → `set_highlighter` clears every stored state (`editor_lines.rs:1395`), and `states_through` (:1368) recomputes them from line 0 down to the viewport. With the viewport at line 50,000 that is 50,000 highlighter calls per caret line change. Two lines with identical text would both be revealed.
   - **Constructs that look ahead or need the whole document** can't be decided line by line: setext headings (`Title` followed by `===`), a table header row (only known once the `|---|` row below it is seen), reference links (`[x]` is a link only if `[x]: url` is defined somewhere), lazy continuation lines, and indented code versus list continuation.
   - *Workaround (build on top):* parse the whole document with pulldown-cmark on edit, store per-line results in a table, and make the highlighter return `state = line_index + 1`, so each call knows its index. Call `rehighlight()` after each reparse. The cost is a reparse plus about one cheap table lookup per line above the viewport. **Unverified.** The spike in ticket T0 should measure it.
   - *zgx change (preferred):* a highlighter that receives the line index, plus `restyle_lines(range)` that invalidates part of the cache without clearing stored states.
2. **There's no "hide this range" primitive** (CodeMirror's `Decoration.replace` without a widget). *Workaround:* a zero-width picture (`inline_svg` with extents `[0, h, 0]`) over `**`, `](url)`, `#` and so on. This is **unverified**: the headless fallback warns that zero-width cells are delicate (`rich_text.rs:667-668`), and with a *highlighter* picture (as opposed to an atom) the caret may still step through the hidden bytes without visibly moving. Using atoms instead gives one caret step, but atoms are editor state: they take part in undo and in the clipboard's ATOMS_TYPE. *zgx change:* `SpanStyle::hidden()` with zero advance where the caret skips the range, or an "atomic" flag for highlighter spans.
3. **Inline pictures are SVG only.** `Picture = (Arc<SvgData>, [f32; 3])` (`editor_lines.rs:701`). Raster images (`![](x.png)`) can't be shown inline in the editor today. A hack, **unverified**: wrap the PNG as a `data:` URI inside an SVG `<image>`. zgx-gpu only disables *path* hrefs (`assets.rs:436`); usvg's default resolves data URIs. The SVG source cap is 4 MiB (`svg.rs:23`). *zgx change:* allow a picture from `ImageData`.
4. **There are no block widgets between lines** (CodeMirror's `Decoration.replace({block: true})` or `Decoration.widget({block: true})`). The editor draws only text, chips, pictures and `LineMark` shapes. *Workaround:* reserve height with `LineInset.below` on the line before (or hide the table's source lines with `LineInset::hidden` and reserve the room above), then place an absolutely positioned view over the editor at `range_boxes(..)`, repositioned in `on_drawn`. That's fine for images. It's hard for **tables** that should be editable in place, since clicks, caret entry and exit, and IME all have to route between the overlay and the text. *zgx change:* a "line widget" (a view mounted in a line's reserved room, scrolled with it).
5. **There's no press callback for highlighter pictures** (only atoms have `on_atom_press`). Checkbox toggling therefore goes through `on_event(PointerDown)` + `offset_at` + `replace_text(range, "[x]")` (`widgets.rs:2461`, one undo step). Built on top, cheap.

**Built on top (no zgx change):** heading sizes, emphasis, strike, inline code chips, link colour and underline, dimmed syntax, quote bars, list indents and bullets as `LineMark`s, code-block washes and sideways scrolling, task checkboxes as SVG pictures with click-to-toggle, Ctrl+click on links, revealing the caret line through `rehighlight` (acceptable up to roughly 10k lines, unverified), and images as overlays (with some effort).
**Needs zgx changes for an Obsidian-quality result:** (1) an index-aware highlighter and range invalidation, (2) hidden, atomic ranges, (3) raster pictures, (4) block widgets in the line flow. These four make up ticket T9.

### 2c. Large files: is "100k lines" true?

- The claim is in `editor_lines.rs:1-7`: "an editor holding a file of 100,000 lines shapes the few in view, not the file".
- **Backed by a unit test at 100,000 lines:** `a_long_file_shapes_only_the_lines_it_shows` (`editor_lines.rs:3093-3125`) builds a 100,000-line text, lays it out, and asserts that the lines shown around line 50,000 are fewer than 40, that the caret of line 99,999 is at `99_999 * row`, that fewer than 45 lines were shaped in total, and that a selection shapes at most one extra line. This tests `LineCache` directly, not the whole widget.
- The **widget-level tests use 10,000 lines** (`zgx/tests/editor_long_documents.rs:12`): scrolling, numbering, typing, undo, select-all and copy, click hit-testing, and wrapped navigation.
- The desktop example `zgxd/examples/large_document.rs` opens a 100,000-line `TextValue` for a smoke script (`scripts/large_document_smoke.py`, which isn't shipped in the crate) that reports open time and RSS.
- Mechanics: text longer than 64 KiB or 2,000 lines is laid out by lines (`editor_lines.rs:816-827`), and **any highlighted editor is always laid out by lines** (`widgets.rs:7714-7718`). About 1,024 shaped lines are kept (`SHAPED_LINES`, :830). Wrapped line heights are estimated until a line is shaped.
- **Caveats for markdown:**
  - Highlighter states are computed from the top down to the viewport the first time, so jumping to the end of a 100k-line file calls the highlighter 100k times once.
  - `rehighlight()` repeats that work (see 2b-1).
  - Use `text_area_value(label, Signal<TextValue>)` (`compose.rs:3785`) rather than `text_area(Signal<String>)` so the text isn't copied.
- **Verdict:** confirmed at the layout layer by a 100k-line unit test, and at the widget layer for 10k lines. I didn't run it (research only), so performance at 100k with heavy styling (size spans, insets, marks) is **unverified**. T0 should measure it.
- The **reading view** needs its own large-file plan. One `rich_text` per block in a keyed column would mount every block, so use `measured_virtual_list` with per-block height estimates, as `zeron_view.rs:183` does.

---

## 3. Parsers and code highlighting

Full tables, with sources: `%TEMP%\offlet-spec\research-web.md`, Part B. Crate sources were downloaded from crates.io and read, not compiled.

### 3.1 Markdown parsers

| | **pulldown-cmark 0.13.6** | **comrak 1.4.0** | **markdown-rs (`markdown`) 1.0.0** |
|---|---|---|---|
| Model | Pull parser, event iterator | Arena AST + renderers | State machine → HTML, or `to_mdast` tree |
| GFM tables / task lists / strikethrough / footnotes | yes / yes / yes / yes (each an `Options` flag) | yes / yes / yes / yes | yes / yes / yes / yes |
| GFM extended autolinks (`www.x.com`, bare URLs) | **No option exists.** Needs a small linkify pass over `Text` events. | yes (`autolink`) | yes ("autolink literal") |
| Raw HTML | Always emitted as `Html`/`InlineHtml` events. That's fine: Offlet shows them as text. | Scrubbed unless `render.unsafe` | Escaped unless `allow_dangerous_html` |
| Math / front matter / wikilinks | yes / yes (YAML, `+++`) / yes | yes / yes / yes (+ Obsidian callouts) | yes / yes / **no** |
| **Source offsets** | `into_offset_iter()` → `(Event, Range<usize>)` **byte ranges**, the direct match for zgx `LineSpans`/byte ranges | `Sourcepos` 1-based line/column; needs converting | `position` with line, column and 0-based byte `offset` on every mdast node |
| Writes Markdown back | no (we don't want it) | `format_commonmark` (re-renders, so normalizes) | no |
| Spec | Aims at 100% CommonMark | CommonMark 652/652, GFM 670/670 | Claims 100% CommonMark and GFM |
| Licence | MIT | BSD-2-Clause | MIT |
| Required deps (`default-features = false`) | **3** (bitflags, memchr, unicase); memchr is already in Offlet's lock file | ~11 (defaults pull in clap, syntect, Oniguruma: always disable them) | **1** (unicode-id) |
| Size proxy | crate 157 KB compressed / 13.8k lines; ~260 KB as WebAssembly (100 KB gzip) | 478 KB / 73.9k lines | 219 KB / 42.5k lines |

**Recommendation: pulldown-cmark** with `default-features = false` and options `TABLES | TASKLISTS | STRIKETHROUGH | FOOTNOTES | YAML_STYLE_METADATA_BLOCKS` (+ `GFM` for alerts). Reasons:
- It's the smallest, with the fewest deps.
- Its event byte ranges are exactly what both views need: Read maps blocks to source lines, and Edit maps them to `LineSpans`.
- It's MIT.

The one gap is GFM autolink literals. Add a ~100-line linkify pass in T3 that follows GitHub's spec rules (https://github.github.com/gfm/#autolinks-extension-).

**Runner-up: markdown-rs.** It has full GFM including autolinks, one dep, and offsets on every node, but it's about 3x more source, has no wikilinks, and the mdast tree allocates. Switch to it if exact GitHub parity matters more than size.

Reject comrak: it has the most deps, gives line/column positions only, and its main strength (a CommonMark writer) is something Offlet must not use.

**Binary cost to expect:** a few hundred KB, about 0.3% of 89 MB. This is **unverified for native** builds; measure with `cargo bloat` in T1.

### 3.2 Code-block highlighting, by binary-size cost

| Option | Size cost | Notes |
|---|---|---|
| None (monospace) | 0 | — |
| **Hand-written lexer** (keywords, strings, comments, numbers, per-language keyword tables for about 15 common languages) | tens of KB (estimate, **unverified**) | `zeron_markdown.rs::highlight` (:541) is a starting point (MIT). Approximate output, no embedded languages. |
| syntect 5.3, `default-syntaxes` + `default-themes` + Oniguruma | **+1.06 MB** on a stripped release binary (measured by yapi PR #160; 0.47 MB of that is syntax definitions). The packdump is 368 KB. | `regex-fancy` (pure Rust) avoids C but is about half the speed and was measured at 10x the memory. Sublime grammars are dated. |
| syntect + a **custom-built** syntax set (about 15 languages) | an estimated **+0.6–0.8 MB** (**unverified**) | Build the packdump once with syntect's `dump` tools and `include_bytes!` it |
| syntect + two-face (bat's set) | about **+0.6 MB more** (its README) | More languages (TOML, TypeScript, Dockerfile) |
| giallo 0.6 (VS Code TextMate grammars) | 1.42 MB dump + engine; delta not published | **EUPL-1.2 copyleft licence**, so reject it for an Apache-2.0 app unless legal says otherwise. The dump feature pulls in zstd (C). |
| syntaxmate 0.3 (pure-Rust TextMate) | whole exe 1.42 MB (3 languages) → 3.97 MB (full) | A young crate |
| tree-sitter-highlight + grammars | about 0.2 MB core + **0.2–3.5 MB per grammar** (Rust about 1.1 MB, C++ about 3.5 MB); 30–36 grammars measured at 41–52 MB native | **Reject.** Too large for Offlet, and it needs a C toolchain per grammar. |

**Recommendation:**
- **v1: hand lexer** (ticket T8), behind `highlight(lang, code) -> Vec<(Range, Token)>`. Cost is about zero. It runs per line in Edit mode as well (the state carries "in a string or comment"), and that interface matches zgx's `SpanHighlighter`.
- **Later**, if users ask for accuracy: replace the inside of T8 with syntect + a curated packdump + Oniguruma (about +0.7–1 MB, about 1% of the binary), without changing callers.
- Don't use tree-sitter or giallo.

---

## 4. Recommended design for Offlet

### 4.1 Modes

| Mode | v1 | What it is |
|---|---|---|
| **Read** (default when a file opens) | yes | A GitHub-style render built from a pulldown-cmark tree with source ranges. Selectable text, zoom, Ctrl+F through zgx's find-in-page. Runs in a virtual list for long files. |
| **Edit** | yes | One `text_area_value` over the exact file text. **v1 look = styled source**: headings larger and bold, emphasis/strike/code/link styled, syntax characters dimmed (not hidden), list indents with hanging bullets as `LineMark`s, quote bar, code-block wash with no wrapping and sideways scroll (`LineInset::nowrap` + scroll group). Smart punctuation and autocorrect left at their default, **off** (`compose.rs:1995-2004`). Spellcheck on for prose only (optional). |
| Source (plain) | yes, as a setting inside Edit | The same editor with `set_span_highlighter(None)` and no insets or marks. Also used automatically for files above a size threshold (suggested: over 50k lines or 5 MB) until T0 measures real numbers. |
| **Live preview** | **v2** | Edit with syntax hidden except on the caret's line, inline checkboxes, inline images, rendered tables. Needs T0's workarounds or T9's zgx primitives (section 2b). |

Switching: **Ctrl+E** toggles Read and Edit (as in Obsidian), plus a two-segment Read/Edit control in the title bar where Save sits. The scroll position carries over through source lines: the top block in Read gives a source offset, and `scroll_to_line` puts that line in Edit; the reverse uses `on_top_line` → block whose range holds that line → `scroll_to` row in the virtual list.

### 4.2 What v1 renders (Read)

CommonMark plus GFM: ATX and setext headings, paragraphs, hard and soft breaks, emphasis/strong/strikethrough, inline code, links (inline, reference, autolinks including GFM `www.` links), images, nested ordered and bullet lists, task lists (**clicking a checkbox in Read flips exactly one byte**, `[ ]` ↔ `[x]`, as a minimal edit to the shared `Signal<TextValue>`, which marks the file dirty; whether it joins the editor's undo history when Edit isn't mounted is for T7 to decide), blockquotes (nested), fenced and indented code with highlighting (section 3), tables with alignment (cells wrap; very wide tables scroll sideways), thematic breaks, footnotes (numbered superscript, list at the end, click to jump), YAML front matter shown as a muted "Properties" code block. **Raw HTML is shown as literal text** in v1. Heading anchors use GitHub's slug rule, so `[x](#some-heading)` scrolls within the document.

**Later (v2+):** live preview; a safe HTML subset (`<br> <sub> <sup> <kbd> <details>/<summary> <img>` going through the image policy); math (`$..$`, which needs a TeX layout engine: large, keep it out); Mermaid (no); an outline/TOC sidebar; wikilinks `[[..]]`; export to HTML (pulldown-cmark's `html` module), DOCX or PDF; pasting images; a table editing UI; Ctrl+B/I/K formatting commands (cheap, could be v1.1).

### 4.3 Text fidelity rules (the "never reformat" contract)

1. Opening and saving without edits writes back **byte-identical** content. Test it with a fixture corpus.
2. Load: detect a UTF-8 BOM and strip it, keeping a flag. Decode UTF-16 LE/BE files that have a BOM, remembering the encoding. Invalid UTF-8 → open **read-only** with lossy decoding and a notice ("This file isn't UTF-8; Offlet can show it but not save it"). Detect line endings: all LF, all CRLF, or mixed. zgx turns everything into LF (`normalize_text`, `widgets.rs:10635`).
3. Save: put back the BOM, the encoding, and CRLF if the file was all CRLF. A **mixed** file is the one case we can't keep exactly. Save it with its majority line ending and say so once in the notice bar. Write to a temp file and rename (the same pattern as `App::write`, `src/app.rs:521-533`).
4. Edits change only the bytes the user typed. Offlet never re-serializes. Any feature that "formats" (Ctrl+B, checkbox toggle, a future table editor) makes a minimal `replace_text(range, ..)` edit.
5. Before saving, check the file's modified time against the one recorded at load. If another program changed it, ask "Overwrite / Reload / Cancel".
6. Tabs, trailing spaces (hard breaks), and a missing final newline are all kept, because the editor holds them as they are.

### 4.4 Links

| Target | Read mode click | Edit mode |
|---|---|---|
| `http:`, `https:` | Opens in the default browser. The tooltip shows the full URL; there's no prompt (GitHub's behaviour). Implemented with `on_click_handled` + `PlatformService::open_url`, or `href` + a `LinkGuard`. | Ctrl+click (plain click places the caret) |
| `mailto:` | Opens the mail client | Ctrl+click |
| `#anchor` | Scrolls to the heading with that GitHub slug | Ctrl+click → moves the caret to that heading |
| Relative or absolute path to `.md` / `.markdown` | Opens in Offlet (with the unsaved-changes prompt). An `#anchor` suffix scrolls. | Ctrl+click |
| Path to another file Offlet opens (`.docx .xlsx .pptx .pdf`) | Opens in Offlet | Ctrl+click |
| Path to any other local file or folder | **Never launch it** (ShellExecute would run `.exe`, `.bat`, `.lnk`, `.url`, `.ps1`). Show "Show in folder" (Explorer `/select,`) and "Copy path". | same |
| `file:` URLs | Convert to a path, then apply the two rows above | same |
| UNC `\\host\share`, `//host/...` | Not opened and not touched (no `exists()` check either). Copy only, with a warning. Reason below. | same |
| `javascript:`, `vbscript:`, `data:`, other schemes | Not opened. Copy only. | same |

Relative paths resolve against the markdown file's folder after percent-decoding, with `/` read as `\`.

### 4.5 Images

| Source | Behaviour |
|---|---|
| Relative or absolute **local** path (PNG, JPEG, GIF, WebP, SVG) | Loaded automatically on a background thread: `std::fs::read` (with a size limit, for example 32 MiB), then `zgx_gpu::assets::decode_image` / `decode_svg`. These are already linked, enforce a 64 MiB / 8192 px cap, and SVG external references are disabled (`zgpu/src/assets.rs:250-442`). Shown with `image(..)` in a box sized from the decoded aspect ratio, `max-width: 100%`. A missing file shows a broken-image placeholder with the alt text. |
| **UNC / network path** (`\\server\x.png`, `//server/x.png`, `file://server/`) | **Blocked until the user asks**, exactly like remote images. On Windows, just reading a UNC path makes an SMB connection that sends the user's NTLM credentials to that server. This is the same class of bug as Outlook's CVE-2023-23397 (https://msrc.microsoft.com/update-guide/vulnerability/CVE-2023-23397). Check the raw string before *any* filesystem call. |
| `http:` / `https:` | **Not fetched by default.** Show a placeholder with the alt text and host, plus a notice-bar action: "This document has N remote images — Load images from example.com / all hosts". The choice lasts for the session and is remembered per document folder later if wanted. Fetch with `ureq` (already a dependency): GET only, no cookies, 10 s timeout, size cap (for example 20 MiB), redirects capped, content-type image/*, then the same decoders. Reason: remote images are tracking beacons and reveal the reader's IP and open time. Typora and Obsidian load them freely, but mail clients block them. Offlet opens files from strangers, so it should behave like a mail client. |
| `data:image/...;base64,` | Decoded locally with a size cap, so no network is involved |
| Edit mode, v1 | No inline images. The `![alt](src)` text is styled like a link. Hovering could show a preview popover (optional). Inline or block images in the editor are live-preview (v2) work. |

### 4.6 Never run anything

- No HTML engine and no webview for markdown. zgx has `web_view` (WebView2), and it must **not** be used here. Raw HTML blocks and inline HTML are shown as text. pulldown-cmark reports them as `Event::Html`/`InlineHtml`, so the renderer can't accidentally render them.
- No scripts, iframes, CSS or forms; there's nothing to run them.
- SVG goes through resvg with external hrefs disabled. resvg runs no scripts.
- No automatic network access of any kind, including link previews and favicons.
- Opening a link never launches a local program (4.4).

---

## 5. Work tickets (parallel branches)

Ground rules so branches rarely collide:
- **T1 lands first** (about half a day). It adds the `Format::Markdown` seam and creates `src/markdown/{mod.rs, doc.rs, parse.rs, read.rs, edit.rs, resources.rs, highlight.rs, view.rs}` as stubs, declared once. After that, each ticket edits only its own file. (Offlet currently declares submodules inline in `src/main.rs`, as in `mod docx { pub mod render; pub mod view; }`. A `src/markdown/mod.rs`, like `src/pdf/mod.rs`, avoids editing `main.rs` per ticket.)
- **Dependencies** (`Cargo.toml`/`Cargo.lock`): T1 also adds the chosen crates (`pulldown-cmark`, and whatever highlighter is chosen), so no other branch touches the lock file.
- Interfaces between tickets are fixed in T1's stubs: type and function signatures with `todo!()` bodies.

| # | Ticket | Files (own) | Depends on | Size |
|---|---|---|---|---|
| **T0** | **Live-preview spike on zgx 0.2.1** (throwaway branch, not merged). One example binary measures: `rehighlight()` cost at 10k/100k lines; hiding `**`/`](url)` with zero-width `inline_svg` and how the caret behaves; raster in SVG `data:` pictures; an image overlay placed from `range_boxes` + `on_drawn` while scrolling; `SpanStyle::size` headings with wrapping. Output: a short report with numbers and a go/no-go for each workaround. | `examples/md_spike.rs` only | — | 2–3 d |
| **T1** | **Format plumbing and stubs.** `Format::Markdown` with `extensions() -> &[&str]` (`md`, `markdown`, `mdown`, `mkd`); `Format::of`, open-dialog filters (`app.rs:212-223`), `register.rs` loop (multiple extensions, `Offlet.md` ProgID), the `unsupported()` text (`app.rs:133-140`) and start-screen text (`ui.rs:326`); `Page::Viewer(Format::Markdown)` arm in `ui::root` (`ui.rs:602-609`) → `markdown::view::viewer` stub; `open_unprompted` arm (`app.rs:233-242`) → `self.load(path, markdown::doc::read, markdown::view::show)`; `App.markdown` field; `close_file` clears it (`app.rs:619`). Adds crate deps. | `format.rs`, `register.rs`, `app.rs` (small), `ui.rs` (small), `main.rs`, `Cargo.*`, stubs | — | 0.5 d |
| **T2** | **File model and fidelity.** `doc::read(&[u8], &str) -> Result<Loaded, Problem>` (BOM, UTF-16, invalid UTF-8 → read-only, line-ending census), `doc::write(path, text, &Loaded)` (endings, BOM, temp+rename), `doc::changed_on_disk`. Unit tests: byte-identical round trip for LF, CRLF, BOM, no final newline, UTF-16; mixed endings reported. | `markdown/doc.rs`, `tests/fixtures/md/*` | T1 stubs | 1 d |
| **T3** | **Parse layer.** pulldown-cmark, `default-features = false` (options: tables, tasklists, strikethrough, footnotes, YAML metadata) plus a GFM autolink-literal pass → `Vec<Block>` with byte ranges, inline runs with ranges, `line → block` index, heading slugs (GitHub rules), link reference resolution. Unit tests: a spec subset, and the property that ranges are slices of the source. | `markdown/parse.rs` | T1 | 2 d |
| **T4** | **Read view.** Block tree → zgx views: `measured_virtual_list` with height estimates, `rich_text` spans, lists, quotes, tables, code-block chrome (copy button), footnotes, task-checkbox click → `replace_text`, `selectable(true)`, zoom (`app.zoom`), theme tokens from `src/theme.rs`. Patterns adapted from `zeron_view.rs`, keeping the MIT notice. | `markdown/read.rs` | T3; uses T5, T8 through their interfaces (stubs until they land) | 4–5 d |
| **T5** | **Resources and safety policy.** `classify(href, base) -> Target` (web/mail/anchor/md/office/local/unc/blocked), `open_target`, an image loader (background thread, cache keyed by resolved path or URL, caps, decode via zgx-gpu), a remote-fetch gate (per-session host allow-list, ureq with limits), UNC detection. Unit tests over a table of nasty inputs (`\\?\UNC\`, `//host`, `file://host/`, `%5C%5C`, `javascript:`, `.lnk`). | `markdown/resources.rs` | T1 | 2 d |
| **T6** | **Edit mode (styled source).** `text_area_value` over the text; a `span_highlighter` that uses the line classification from T3 (state = line index + 1, or a self-contained line lexer if T3 isn't ready); `line_insets` (heading space, list hanging indent, code `nowrap` + scroll group); `line_marks` (quote bar, code wash, bullets); `group_scrollbar`; autocorrect and smart punctuation off; Ctrl+click links through T5; optional Ctrl+B/I/K. | `markdown/edit.rs` | T3 (or none, with its own lexer), T5 for links | 3–4 d |
| **T7** | **App wiring.** A per-format `save`/`save_as`/`write` (today they're xlsx-only: `app.rs:521-582`, filter "Excel workbook", temp `xlsx.offlet-saving`); `dirty` = text differs from saved text (undo back to saved clears it, as commit `1216767` does for xlsx); the external-change prompt; title-bar Save visible for Markdown (`ui.rs:63-66`); Ctrl+S / Ctrl+Shift+S / Ctrl+E in `shortcuts` (`ui.rs:509-570`); the Read⇄Edit switch with scroll mapping; the notice bar for remote images and encoding. | `app.rs`, `ui.rs`, `markdown/view.rs` | T1, T2; mounts T4, T6 | 2 d |
| **T8** | **Code-block highlighter** with the chosen option (section 3): `highlight(lang, code) -> Vec<(Range<usize>, Token)>` and `Token → colour` for the light and dark themes. Used by both T4 and T6 (in T6 through the line state). | `markdown/highlight.rs` | T1 | 1–2 d |
| **T9** | **zgx upstream primitives** (external repo or a fork): line-index-aware highlighter + `restyle_lines(range)`; hidden/atomic highlighter spans; raster pictures (`ImageData`) in lines; block "line widgets" (a view mounted in a line's reserved room). | zgx repo | T0 report | weeks, external |
| **T10** | **Live preview mode (v2).** Reveal syntax on the caret's line, hide it elsewhere, checkbox pictures, inline images, rendered tables as line widgets. | `markdown/live.rs` | T6 + (T9 or T0 workarounds) | 1–2 wk |

**Dependency graph**

```
T1 ──┬─> T2 ──────────────┐
     ├─> T3 ──┬─> T4 ──────┼─> T7  (v1 ships)
     ├─> T5 ──┤            │
     ├─> T8 ──┤            │
     │        └─> T6 ──────┘
     │             │
T0 ──┴──> T9 ──────┴─> T10 (v2)
```

Waves: **Wave A** (parallel): T0, T1, then T2, T3, T5, T8 as soon as T1's stubs merge. **Wave B**: T4, T6. **Wave C**: T7 (the only branch besides T1 that edits `app.rs`/`ui.rs`). **v2**: T9 → T10.

Overlap: only T1 and T7 touch `app.rs`/`ui.rs`, and they run one after the other. Only T1 touches `Cargo.*`, `format.rs`, `register.rs` and `main.rs`. Every other branch owns one new file.
