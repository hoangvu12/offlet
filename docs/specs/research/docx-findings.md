# Offlet: full .docx editing, research findings

Date: 2026-12-09. Read-only research. Nothing was compiled or run, and no other machine was used. Every statement comes from reading source code, doc comments and tests.

Sources:

- Offlet repo: `C:\Users\ADMIN\Desktop\nguyenvu\offlet` at `1216767`.
- Crates: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. This document abbreviates them as follows.
  - `DE` = `betteroffice-docx-edit-0.6.0/src`
  - `DL` = `betteroffice-docx-layout-0.6.0/src`
  - `DX` = `betteroffice-docx-0.6.0/src`
  - `DP` = `betteroffice-docx-parse-0.6.0/src`
  - `DR` = `betteroffice-docx-raster-0.6.0/src`
  - `Z` = `zgx-0.2.1/src`
  - `ZD` = `zgx-desktop-0.2.1/src`
- WordCraft: `github.com/storytold/wordcraft` at `13bc52a9c6c81f16a0f9deaa1e7c3a92da9ccae3`, read with `gh api`. Raw copies are in `%TEMP%\offlet-spec\wordcraft\`.

The full per-question detail is in three appendices at the end:

- Appendix A: the WordCraft inventory.
- Appendix B: the BetterOffice editing API inventory.
- Appendix C: zgx input, IME, clipboard and drawing.

The sections below are the synthesis, and they are where the answers to questions 2, 3, 5 and 6 live.

---

## 0. Conclusions in brief

1. **Saving edits is the biggest gap.** BetterOffice 0.6.0 has a good minimal-change DOCX writer (`docx_parse::serializer::write_docx_s13`). But no Rust code converts a live `EditingDoc` back into the `DocumentBody` model that writer needs. The JS package does that conversion, and the crate's tests write it by hand (`DE/../tests/edit_batches.rs:1877-1954`). `EditSessionCore::materialize_docx` (`DE/session/crdt.rs:212`) returns the *source* package, not the edits. Offlet would have to write this mapping itself. The only native save that exists is `betteroffice_docx::Document::save`, and that `Document` can only edit the text of single-run paragraphs.
2. **The editing engine exists and is incremental.** `EngineSession` (`DE/engine.rs:2549`) has the following:
   - lowering from the Yrs stories
   - per-paragraph measurement caching by fingerprint
   - incremental pagination
   - incremental display-list builds
   - hit testing (`DL/hit.rs`), which maps a point to a document position
   - caret and range rectangles
   - vertical caret movement

   Every text primitive carries `docStart`/`docEnd`, and glyph runs carry per-glyph `cluster` byte indexes (`DL/display_list.rs:945-1075`). The mapping from display positions to story offsets is `EditingDoc::geometry_position_outline` (`DE/geometry.rs:75`).
3. **The native host facade hides the display list.** `EditSessionCore` keeps its engine in a `pub(crate) engine` field (`DE/session/mod.rs:87`). Its fast typing path (`apply_input`, `apply_delete`) returns only a binary `FrameDelta` (`DE/frame_delta.rs`), and no Rust decoder for that format ships. A Rust host has two choices:
   - (a) Drive `EngineSession` directly. Its display list is readable without copying through `with_display_list`, but the per-keystroke "resident" fast path (`edit_resident_text`) is `pub(crate)`.
   - (b) Vendor-patch one public accessor onto `EditSessionCore`.

   Section 3 explains both.
4. **The display list can be painted directly with zgx `canvas`.** Offlet already does this for PPTX (`src/pptx/paint.rs::paint`). The gap is that zgx has no API for drawing positioned glyph runs. The fix is to draw glyphs as paths from `ooxml_text::FontStore::outline_glyph` (`betteroffice-ooxml-text-0.6.0/src/outline.rs:138`), cached per glyph. `docx-raster` only produces whole pages as PNG bytes (`DR/lib.rs:264`), which is too slow for typing.
5. **zgx IME only works with its own text widgets.** IME composition, including Windows Telex and pinyin, reaches only zgx's built-in `text_input`/`text_area` (`ZD/native_ime.rs:45`, `Z/widgets.rs:6674`). A canvas editor needs one of these:
   - a hidden or over-the-spot `text_area` proxy, a pattern Offlet already uses for the xlsx cell editor
   - a fork of `zgx-desktop`'s TSF `TextStore`

   Plain keys, `InputEvent::Text`, clipboard text/HTML/image, the pointer and double or triple clicks all work for custom widgets. Caret blink has to be built.
6. **WordCraft is a wide target.** It reports 517 of 529 catalog features with a registered command, with per-area depth of 52-85%. BetterOffice covers the text, run and paragraph formatting core, tables, inline images, comments, track changes, find, undo and headers/footers/notes *text*. It has nothing for these:
   - creating or modifying styles
   - shapes and text-box text
   - fields and TOC generation
   - bookmarks
   - inserting notes
   - creating headers
   - columns (typed)
   - spelling
   - RTF/HTML import
   - PDF export

---

## 1. WordCraft feature inventory (question 1)

The full tables are in **Appendix A**. Each feature has a status in WordCraft's own words and a source. Summary per area:

| Area | WordCraft depth (docs/target-app-parity.md) | Done | Partial / missing per WordCraft |
|---|---|---|---|
| Text and character formatting | 84% | font, size, B/I/U variants, strike, sub/sup, caps, hidden, effects, highlight, colour, spacing/scale/position, kerning, change case, format painter, Font dialog | ligatures partial; eastAsianLayout not laid out; fitText and kashida missing; font substitution partial |
| Paragraph | 84% (same row) | alignment, indents, spacing, tabs, borders, shading, keep options, outline level, RTL, drop cap, sort | hyphenation partial (5 languages); bidi partial |
| Styles | 77% | gallery, create/modify/update/delete, pane, inspector, manage, style sets, themes | style separators missing |
| Lists | 78% | bullets, numbering, multilevel, define formats, restart/set value, autoformat-as-you-type | list styles missing; Define dialog depth partial |
| Tables | 78% | insert/draw/erase, row/col/cell ops, merge/split, autofit, styles, borders, sort, formula, on-page handles (95%) | row splitting, floating, nested and RTL partial; tracked row deletion missing |
| Images and shapes | 64% | pictures (WMF/EMF too), picture format, shapes, text boxes, WordArt, wrap modes, group, selection pane | tight/through wrap, rotation and shape effects partial; charts/SmartArt 30%; online pictures, screenshot and 3D missing |
| Page layout and sections | 74% | margins, size, orientation, columns with balancing, section breaks, line numbers, vertical alignment, page borders, watermark | gutter/mirror and document grid partial; compat modes partial |
| Headers and footers | 74% | galleries, different first page and odd/even, link to previous, page numbers, double-click to edit | none listed |
| Footnotes/endnotes | 60% | insert, options dialog, separators round-trip | page-bottom layout partial; continuation contradicted between docs |
| Fields and TOC | 65% / 74% | TOC with switches, Field dialog, update fields, PAGE/NUMPAGES/PAGEREF/STYLEREF/SEQ/REF, cross-references, captions, index, citations, content controls | some field formats partial; legacy form fields contradicted |
| Comments | 72% | add, delete, resolve, reply, balloons, pane, `commentsExtended`/`Ids` | modern threads and @mentions missing |
| Track changes | 72% | on/off, display modes, accept/reject, insert/delete/formatting revisions, compare, restrict editing | move tracking contradicted; insert/delete balloons missing |
| Find and replace | 85% | navigation pane, replace all, Go To, advanced, wildcards, regex, smart-quote-insensitive | none listed |
| Clipboard | 85% | cut/copy/paste, paste special, keep text only, clipboard pane, spike, HTML+RTF on the system clipboard | Paste Options button missing |
| Proofing | 52% | spell-as-you-type, F7 pane, custom dictionary, thesaurus, word count, autocorrect | grammar rule-based only; 10 languages; Translate missing |
| View modes | 70% | print, web, draft, outline, read mode, focus, zoom, navigation pane, ruler, marks | Split placeholder; Windows partial; Master Document missing |
| File formats | 60% | docx/docm/dotx read+write, encrypted docx, PDF export, txt, md | .doc read-only; rtf/odt/html partial; PDF open missing |

WordCraft's command catalog is `crates/engine/src/catalog.rs` (`CATALOG`, 529 `Tab|Group|Feature|command id` rows). Commands live in `crates/engine/src/cmd/*`. `docs/parity-checklist.md` is generated from them. Several WordCraft docs contradict each other, and Appendix A lists where.

Points from its architecture worth copying (ideas, not code):

- Every edit is a command id that goes through one `Session::run`.
- Undo uses whole-document snapshots with structural sharing.
- Pre-edit text is drawn at the caret and never stored in the model.
- Pages are cached per page and painted from the display list.
- Hit testing lives in layout.

---

## 2. What BetterOffice 0.6.0 provides per area (question 2)

The full API list is in **Appendix B**. It names every `EditOperation` variant, `RawOp`, the direct ops and their signatures.

The key: "BO" means the API exists in BetterOffice. "Offlet builds" means UI or glue code on top of a BO API. "Not possible" means there is no BO API, and building it would mean writing OOXML outside BetterOffice or forking it.

| Area | BO editing API (file) | Layout/render | Save | Offlet builds | Not possible in BO 0.6.0 |
|---|---|---|---|---|---|
| **Character formatting** | `toggle_format(ctx, StoryRange, SimpleFormat::{Bold,Italic,Underline,Strike,Superscript,Subscript})`, `format_range(ctx, range, &InlineFormatDelta{bold, italic, underline, strike, color, highlight, font_size, font_family, language, other})`, `clear_formatting` (`DE/format.rs:1296-1636`). Batch: `EditOperation::FormatText` with marks `bold/italic/underline/strike/verticalAlign/color/highlight/fontSizePt/fontFamily` (`DE/format.rs:586`) | yes; display list carries `allCaps`, `smallCaps`, `hidden`, `textEffect`, `emphasisMark` | `DP/serializer/run.rs serialize_text_formatting` writes b, i, caps, smallCaps, strike, dstrike, u, color, highlight, sz, rFonts, spacing, w, kern, position, vertAlign, shd, vanish, emboss, imprint, outline, shadow, em, lang, rStyle | toolbar and Font dialog; caps, smallCaps, spacing, scale and position through the untyped `InlineFormatDelta.other` / `RawOp::Format` attribute names (`DE/format.rs:838-868`) | `highlight: none` and `verticalAlign: baseline` are refused by the batch vocabulary (use direct `format_range` instead) |
| **Paragraph** | `set_paragraph_attrs(ctx, &ParaSelector, &ParaAttrDelta)` (alignment, lineSpacing(+Rule), spaceBefore/After, indents, hanging, bidi, tabs, `other`), `add_tab_stop`, `remove_tab_stop`, `increase_indent`/`decrease_indent`, `split_paragraph`, `merge_paragraphs` (`DE/ops/paragraph.rs`) | yes (keepNext, keepLines, widow, pageBreakBefore, borders, shading lowered at `DE/bridge/mod.rs:5629-5761`) | paragraph patches | Paragraph dialog; borders and shading via the `other.borders` / `other.shading` maps | none for the basics |
| **Styles** | apply only: `EditOperation::SetParagraphStyle`, `restyle_paragraphs`, `apply_paragraph_style` (`DE/ops/paragraph.rs:936`), `next_paragraph_style` | yes (styles read from the source package) | styles.xml is never rewritten except for `w:lang` (`DE/style_languages.rs`) | styles gallery for *existing* styles | **create / modify / delete style**, style sets, themes. Offlet would have to rewrite `word/styles.xml` itself after `write_docx_s13`, then re-seed so layout sees the change |
| **Lists** | `ensure_list_definition[_after](ctx, story, para_id, ListKind{Bullet,Numbered}, lead)` (`DE/list_definitions.rs:514`), then `set_paragraph_attrs` with the returned `numPr`; level through `numPr.ilvl` in `other` | yes; list markers (`DE/list_marker.rs`) | `S13SaveRequest.numbering` | bullet/number buttons, Tab/Shift+Tab level, autoformat-as-you-type | custom multilevel definitions, restart/continue API, list styles |
| **Tables** | `insert_table(ctx, Position, rows, cols) -> TableReceipt`, `insert_table_fragment`, `insert_row/column`, `delete_row/column/table`, `merge_cells`, `split_cell[_grid]`, `set_cell_shading/borders/text_format`, `set_column_width`, `set_row_height`, `set_table_width`, `set_table_properties` (`DE/ops/table.rs:1972-3114`); cell selection `set_cell_selection` (session) | yes (`DL/table_grid.rs`, row breaking) | `S13TablePatch`, `table_splice.rs` | grid picker, context menu, on-page handles | table styles create/modify, sort, formula, convert text↔table; there are no table ops in the batch API |
| **Images** | `EditSessionCore::insert_image(story, para, offset, payload_json, ..)` (`DE/session/controls.rs:14`) = `insert_embed(.., "image", ..)`; `set_image_geometry[_at]` (width, height, wrapType, crop, dist*, ...); `move_embed` | yes (inline and floating, `DL/floating_objects.rs`) | **new media parts and relationships are host-side** | file picker, resize handles, wrap menu, media part writing | anchor position setter (only raw payload keys) |
| **Shapes / text boxes** | none: opaque `shape`/`textBox`/`chart`/`opaqueDrawing` embeds (`DE/seed.rs:3296`, `DE/bridge/shapes.rs`) | rendered | preserved | n/a | **insert or edit shapes, text-box text, charts, SmartArt** |
| **Page layout / sections** | `EditOperation::SetSectionProperties{orientation, pageWidth, pageHeight, margins{..}}` (other keys refused, `DE/sections.rs:~155-200`), `InsertSectionBreakAfter{kind}`, `insert_section_break`, `insert_page_break`, `set_section_margins`, `list_sections` | yes (columns, balancing, line numbers, page borders laid out: `DL/column_balancing.rs`, `DL/section_breaks.rs`) | `DP/serializer/section_patch.rs` | Page Setup dialog | **columns, line numbering, page borders, vertical alignment, title page, odd/even flags have no typed setter** (raw `set_paragraph_attr(para, "sectPr", ..)` only; round-trip unverified) |
| **Headers/footers** | text, format, table and image ops work on `"hf:{rId}"` stories; `list_stories` gives `uses{section_index, variant}`; `set_header_footer_aliases`; `insert_watermark` | yes (`DL/header_footer.rs`, `DL/hf_bands.rs`); the hit test reports `region: header/footer` + `rId` | `S13SaveRequest.header_entries/footer_entries` (host builds the model) | double-click to edit and switch story | **create a header/footer part, link/unlink, different first or odd/even toggles** |
| **Footnotes** | text ops on `"fn:{id}"`/`"en:{id}"`; `noteRef` embed; separator state | yes (`DL/footnotes.rs`, `DL/endnote_flow.rs`); hit test reports `region: footnote` + `noteId` | `S13SaveRequest.footnotes/endnotes` | edit in place | **insert or delete a note** (no API; could be assembled from `insert_embed("noteRef")` + `create_story("fn:N")`, but the save mapping is the host's) |
| **Fields / TOC** | none to insert or update; `field` embeds preserved (`fieldData`, `instruction`, `displayText`) | PAGE/NUMPAGES/DATE/TIME evaluated at layout (`DE/bridge/mod.rs:3647-3690`); SEQ projected | preserved | n/a | **insert field, update fields, generate TOC** (Offlet could build TOC paragraphs from `headings_json` + `export_structured_with_pages` page map, but that is a large job) |
| **Hyperlinks / bookmarks** | `set_hyperlink(ctx, StoryRange, Option<Any>{href, tooltip, anchor})` (`DE/format.rs:1544`) | yes | yes | link dialog, Ctrl+click | **bookmark add/remove** (`DE/ops/bookmarks.rs` is crate-private) |
| **Comments** | `add_comment(&[StoryRange], author, date, body)` (`DE/lib.rs:1733`), `set_comment_ranges`, `update_comment_metadata({done, parentId, body})` for resolve and reply, delete via `RawOp::RemoveComment`, `list_comments`, `comment_anchors` | comment range highlight in the display list | `DP/serializer/comment_splice.rs`, `parts.rs` (commentsExtended/Ids) | comments pane and anchors | comment bodies are opaque `Any`, not rich editable stories |
| **Track changes** | record per call: `EditCtx::local(..).suggesting()` / `author_name` args / `EditStep.suggest`; `accept_change`/`reject_change(ctx, &ChangeTarget)` (`DE/ops/resolve.rs:514`), `settle_revisions`, `list_revisions`, `list_changes` | revision washes in the display list | ins/del/pPrChange/rPrChange/trIns/trDel written | a document-level "Track Changes on" flag (BO has none), reviewing pane | tracked column insert/delete and merge/split (always direct) |
| **Find / replace** | `find_text(&FindTextRequest)` (exact, case-sensitive, `DE/target.rs:1695`), `search_text(query, case_sensitive, limit)` across stories (`DE/search.rs:166`), batch `ReplaceText` with `TextTarget::Range` list | highlight via `range_rects*` | n/a | case-insensitive, whole word, regex, replace-all UI (one batch of ranges) | regex/wildcard search in BO |
| **Clipboard** | paste: `replace_range_rich(ctx, range, Vec<RichRun>)` (`DE/ops/text.rs:751`), `insert_table_fragment`; copy: `selection_text_json`, `export_structured`/`render_docx_markdown` (read-only) | n/a | n/a | HTML→RichRun parser (reuse `src/xlsx/html.rs` ideas), RTF via `clipboard-win`, copy as HTML | DOCX-fragment, HTML and Markdown import |
| **Proofing** | none | display list has no squiggle primitive; draw via `range_rects` overlay | n/a | spelling engine plus dictionaries, squiggles, context menu | grammar |
| **View modes** | n/a | print layout only (page display list); no draft/web/outline layout | n/a | zoom, page width, navigation pane from `headings_json` | draft/web/outline layouts |
| **Undo/redo** | `UndoSession` (`DE/undo.rs`): yrs `UndoManager` over all stories, `undo/redo/can_undo/add_undo_barrier/set_capture_mode(Auto 500 ms | Manual)` | n/a | n/a | dirty tracking (xlsx uses undo depth, `src/app.rs:503`) | n/a |
| **File formats** | open: `seed_from_docx(doc, bytes)` (`DE/seed.rs:7973`); compare: `compare_docx_json` (body text only) | PNG only (`DR`) | DOCX only (`write_docx_s13`, minimal splice, `SaveReport`) | **the EditingDoc → S13SaveRequest mapping (see risk 1)**; .txt and .md export via `export_markdown` | PDF export (none in docx crates; `DR` makes PNG only), RTF, ODT, .doc |

Two more host-side gaps:

- **Font resolution.** `betteroffice_docx::font::FontRegistry` is `pub(crate)` (`DX/font.rs:17`). An Offlet host driving `EngineSession` has to repeat what `DX/render.rs::seeded_display_list` (`:240-288`) does: call `layout_font_requirements_json`, resolve with `betteroffice_fonts::manager`, register the fonts, build `fontChains`, and run layout inside `docx_layout::with_measure_font_store` (`DL/native.rs:4`).
- **Dependencies.** `betteroffice-docx` re-exports only `EditingDoc`, `EditCtx`, `StoryRange`, `Loc`, `FormatPolicy` and a few more (`DX/lib.rs:38-41`). It does not re-export `EngineSession`, `UndoSession`, `layout_request` or `docx_layout::hit`. Offlet has to add `betteroffice-docx-edit`, `betteroffice-docx-layout` and `betteroffice-ooxml-text` 0.6.0 as direct dependencies, pinned to the same version.
- **CJK fonts.** Offlet's `Cargo.toml` enables `fonts-latin` and `fonts-intl` but not `fonts-cjk` (the crate default has it). Chinese text will measure and draw with fallbacks unless that feature is added, which costs binary size.

---

## 3. The editing loop (question 3)

### 3.1 The pieces and who owns them

```
.docx bytes ──seed_from_docx──▶ EditingDoc (yrs CRDT: stories map, one Y.Text per story)
                                   │  edits: EditingDoc ops / apply_edits / RawOp
                                   ▼
                       EngineSession (DE/engine.rs:2549)
   lower stories → LayoutBlocks ─▶ measure (cached per paragraph fingerprint) ─▶ paginate (regions:
   sections, headers/footers, notes) ─▶ DisplayList (DL/display_list.rs) retained in `display.list`
                                   │
          ┌────────────────────────┼────────────────────────────┐
          ▼                        ▼                            ▼
   paint (DR raster → PNG,   hit testing (DL/hit.rs,      FrameDelta v1 binary (for the
   or Offlet canvas painter) pure fns over &DisplayList)  browser host; no Rust decoder)
```

- `EditingDoc` (`DE/lib.rs:820`): positions are `Position{story, index}` in **UTF-16 units, with every embed counting 1** (pilcrow, table, image, field). The paragraph-keyed form is `Loc{story, para, offset}` (`DE/op.rs:186`), converted with `EditingDoc::locate(&Loc) -> Position` and `loc_at`.
- `EngineSession` is `pub` and has the public methods used below. It contains `Rc`/`RefCell` fields (`DE/engine.rs:2551-2592`), so **it is `!Send`**. It must be created and used on a single thread.
- `EditSessionCore` (`DE/session/mod.rs:85`) is `EngineSession` + `UndoSession` + local selection + source bytes, with a JSON-string API. Its `engine` field is `pub(crate)` and there is no accessor. Grep found no `fn engine`.

### 3.2 Opening and the first layout (the native recipe BetterOffice itself uses)

`DX/render.rs::render_png_from_model` (`:169-197`) and `seeded_display_list` (`:240-288`) are a complete native example:

1. `let engine = docx_edit::EngineSession::new(client_id);`
2. Call `docx_edit::seed_from_docx(engine.doc(), &bytes)`, or `seed_from_parsed_docx(doc, envelope, parts, bytes)`.
3. Build the package JSON from `docx_parse::parse_docx_s9_wire(bytes, S9ParseOptions{..})`, or from `layout_package(model)`. Then build the request with `docx_edit::layout_request::region_layout_request(&package, page_gap)` and add `request["measurement"] = layout_request::measurement(&package)` (`DE/layout_request.rs:5,12`).
4. Fonts:
   - `engine.layout_font_requirements_json(&request)` gives the required families.
   - Resolve them with `betteroffice_fonts`, register them, and set `request["measurement"]["fontChains"]`.
5. Run `docx_layout::with_measure_font_store(&mut store, || engine.layout_document_with_regions_retained(&request))`. This is the full region pass, retained for later edits. For big files, `begin_region_layout(input)` / `resume_region_layout(blocks)` (`DE/engine.rs:7600,7612`) measure a step at a time.
6. Display list:
   - `engine.build_display_list_frame(extras_json, epoch)` (`:11881`) builds and retains the typed `DisplayList` and returns `FrameDelta` bytes, which a native host ignores.
   - `extras_json` is `{"headersFooters": ..., "fontChains": ...}` (see `retained_page_display_list`, `:12465-12498`).
   - The host then reads the list without copying: `engine.with_display_list(|dl: &DisplayList| ...)` (`:12457`).
   - Alternative: `engine.retained_page_display_list(&chains, page)` (`#[doc(hidden)]`, "not part of the stable API") builds one page. That is what `render_png` uses today.

### 3.3 After an edit: relayout

- **Fast resident path.** It is used only through `EditSessionCore`:
  - `apply_input(text, expected_frame_epoch) -> Vec<u8>` and `apply_delete(direction, epoch, count)` (`DE/session/input.rs:269,394`)
  - `edit_text_resident(..)` + `layout_document_with_regions_after_edit(input)` (`DE/session/text.rs:78`, `DE/session/layout.rs:83`)
  - Under these, `EngineSession::edit_resident_text` (`DE/engine.rs:5538`, **`pub(crate)`**) and `apply_and_layout` (`:11425`, pub) run.
  - It needs a collapsed selection inside a paragraph that `can_apply_input` admits (`:10299`). That means the body story, or a nested body story such as a table cell once region layout is on, with measurement templates and display extras already built.
  - The steps (`apply_and_layout_regions_resident`, `:11513-11519`):
    - re-lower the body. Only the one paragraph is re-lowered when `set_local_lowering(true)`.
    - re-measure only paragraphs whose fingerprint changed (`resident_layout_input_from_blocks`, `:10399-10404`)
    - paginate incrementally when eligible
    - rebuild only damaged display pages (`build_display_list_value_from_resident_incremental`, `DL/lib.rs:387`)
  - It falls back to the full pass for floats, notes, structural changes, or a change in page count (`:11516-11518`).
  - Paragraph split: `split_resident_paragraph` (`:5523`, pub(crate)) also keeps the fast path for body paragraphs.
- **Full pass.**
  - `EngineSession::layout_document_with_regions_after_edit(&request, story: Option<&str>)` (`:11471`, pub) takes the resident path only when the last edit was `edit_resident_text`, and otherwise reruns `layout_document_with_regions_retained`.
  - The full pass still reuses retained measurements for unchanged blocks. For example, "a split in a table cell keeps the full pass, which reuses the measurement of the table's other cells" (`:5517-5521`).
  - After it, call `build_display_list_frame` again. It is incremental against the previous frame and can be limited to visible pages with `set_display_window(start..end)` + `set_windowed_incremental_builds(true)` (`:12193-12216`).

**What a keystroke costs is not documented with numbers.** The engine has instrumented twins for measuring it:

- `EditSessionCore::apply_input_profiled` / `apply_delete_profiled` + `apply_input_profile_json()` (`DE/session/input.rs:315-458`) report `selectionMs, editMs, lowerMs, measureMs, paginateMs, displayInputMs, displayBuildMs, displayFinalizeMs, encodeMs`.
- `EngineSession::stats()` (`:6614`) has resident reuse counters.

The spike in §5 has to measure these. For comparison, WordCraft claims "1.4 ms relayout on a 188-page document" for its own engine.

### 3.4 Pointer to story offset

1. Convert the window point to a page index and page-local px. The display list is in CSS px at 96 dpi, and `DisplayPage.width/height` are page sizes. Offlet's view already computes page rectangles (`src/docx/view.rs:183-196`). Divide by zoom.
2. Call `docx_layout::hit::hit_test_regions(&dl, page_index, x, y) -> Option<RegionHit{region: Body|Header|Footer|Footnote|Endnote, r_id, note_id, pos: Option<i64>, target: HoverTarget}>` (`DL/hit.rs:1543`). It is a pure function over `&DisplayList`, so the UI thread can run it on its own copy. The JSON twin is `EngineSession::display_hit_test_regions_json` (`DE/engine.rs:12534`). `HoverTarget` gives the pointer cursor: text, image or none.
3. `pos` is a **display position**, a ProseMirror-like tree coordinate: a paragraph wrapper at `pmStart`, content at `pmStart + 1 + offset`, inline controls counting their boundaries. This is not a story offset. Map it with `EditingDoc::geometry_position_outline("body") -> GeometryRead<BTreeMap<story, GeometryStoryOutline{content_start, size, paragraphs: Vec<GeometryParagraphOutline{para_id, display_start, length, leading, controls: Vec<[story_offset, display_units]>}>}>>` (`DE/geometry.rs:28-82`). Header/footer `pos` values address that part's own position space, which is `hf:{rId}` (`DL/hit.rs:31-44`), and note `pos` values address `fn:{id}`/`en:{id}`. Build a sorted index per story from the outline and binary-search it, which gives `(story, para_id, utf16_offset)`. Rebuild the index after every edit, or update it from the receipt.
4. Selection: keep `(story, para_id, offset)` anchor and head as sticky positions:
   - `EditSessionCore::set_selection(story, anchor_para, anchor_off, head_para, head_off)` (`DE/session/selection.rs:18`), or
   - for an `EngineSession`-direct host, `yrs::StickyIndex` through `EditingDoc`'s sticky helpers (`DE/sticky_positions.rs`, crate-private), or by recomputing from receipts.
   - Selections cover a single story only.

### 3.5 Story offset to caret rectangle and selection rectangles

- `docx_layout::hit::caret_rect(&dl, pos) -> Option<CaretRect{page_index, x, y, height}>` (`DL/hit.rs:1900`) covers body positions. It is a linear scan over pages, so cache by page span. Session form: `resident_caret_snapshot(Some((para_id, offset)))` (`DE/engine.rs:12500`), which computes `pos = paragraph pmStart + 1 + offset` (`resident_paragraph_position`, `:2890-2998`).
- For header, footer and note carets, use `range_rects_in_region(&dl, RegionScope, from, to)` (`DL/hit.rs:2060`) with `from == to`. Alternatively use a zero-width rect from `range_rects_in_region`. Body-only shortcut: `range_rects(&dl, from, to)`.
- Selection highlight: `range_rects` / `range_rects_on_pages` / `RangeRectIndex` (`DL/hit.rs:1729-2060`) return `RangeRect{page_index, x, y, width, height}`.
- Up and Down: `docx_layout::hit::vertical_move(&dl, pos, VerticalDirection::{Up,Down}, goal_x) -> Option<VerticalMove{position, goal_x}>` (`DL/hit.rs:846`).
- Left, Right, Home, End and word moves are **not** in BO. Offlet computes them on the paragraph text: graphemes and words through `unicode-segmentation`, which BO already uses, on `EditingDoc::paragraphs(story)`. For bidi text, use visual order from glyph `rtl`.

### 3.6 Does the layout output carry glyph-to-text mapping?

Yes:

- **`GlyphRunPrimitive`** (`DL/display_list.rs:945`) has `text` (source text), `glyphs: Vec<PlacedGlyph{id, x, y, cluster (BYTE index into text), advance}>` (`:1058-1075`), `font_id` (into the measurement `FontStore`), `size`, `rtl`, and `#[serde(flatten)] attrs: DocAttrs`.
- **`DocAttrs`** (`:317`) has `doc_start`/`doc_end`, `fragment_doc_start/end`, `para_id`, `block_id`/`block_key`, table cell, content-control ancestry, and revision and comment state. The module docs say "This is the only channel through which a painted primitive can be mapped back to the document".
- **`TextRunPrimitive`** (fallback when there are no font chains) carries a CSS font plus optional `CanvasTextCluster{text, offset, source_range}`.
- **`DisplayPage`** (`:108`) has `content_bounds`, `column_bounds`, section and page numbers, `primitives` (paint order), `header`/`footer: Option<HfRegion>`, `note_areas`, `page_borders`, `background`, `watermark_primitive_count`.
- **The page map for export**: `EngineSession::export_structured_with_pages(&PageExportOptions)` (`DE/engine.rs:12651`).

### 3.7 Drawing the display list directly instead of rasterising

How `docx-raster` consumes it:

- `render_page_cached_scaled(&DisplayList, page, &RenderResources{fonts: &FontStore, font_chains, images}, &mut GlyphCache, &mut ImageCache, scale) -> RenderedPage{bytes: PNG, skipped_*}` (`DR/lib.rs:264-294`).
- It allocates a full-page tiny-skia `Pixmap`, then `Renderer::paint_page` (`:510-598`, private) paints in this order:
  1. background
  2. page borders at the back
  3. the watermark prefix
  4. header and footer primitives
  5. body primitives
  6. note separators and notes
  7. page borders at the front
- Each primitive goes through `paint_primitive_core` (`:645`): Text → `font::paint_text`, GlyphRun → `font::paint_glyph_run` (glyph outlines from `FontStore`), Rect, Line, Image, Shape, Decoration. Optional clip rects come from `DocAttrs`.
- **Output is always PNG-encoded bytes of the whole page**: no dirty rects and no way to paint into a caller's pixmap. Offlet then PNG-decodes them (`src/docx/render.rs:94-107`). That is acceptable for the idle viewer but not for re-rendering the edited page on every keystroke at 2× DPI.

The direct-draw options:

- **zgx `canvas` (recommended).** It follows the existing precedent `src/pptx/paint.rs::paint(canvas, list, images, Placement)`, which already maps a BetterOffice display list to `Canvas::fill/stroke/clip/image/text_transformed`. The mapping for docx:

  | Display-list item | zgx call |
  |---|---|
  | `Rect` | `fill(Path::rectangle)` |
  | `Line` / underline / strike `Decoration` | `stroke(Path, Stroke{dash})` |
  | `Shape{ShapePathCommand}` | `Path::builder()` |
  | `Image{src data: URL or media}` | `canvas.image(Arc<ImageData>)`, decoded once and cached by src |
  | `GlyphRun` | **one filled `Path` per glyph from `FontStore::outline_glyph(FontId, glyph_id)`** (`betteroffice-ooxml-text-0.6.0/src/outline.rs:138`), cached as a unit-size path per (font, glyph), transformed by `PathBuilder::transform(Affine::scale(size/upem).then(translate(x, y)))` |

  - The `FontStore` is reachable through `EditSessionCore::with_measure_fonts_ref(|store| ..)` (`DE/session/fonts.rs:19`), or the host's own store when driving `EngineSession`.
  - Drawing glyphs as paths keeps exact layout positions, so caret and paint agree. It also avoids zgx's 8-layer limit for interleaved text (`Z/canvas.rs:844`).
  - Fallback: `CanvasText` with `FontFamily::Named` + `add_font` per run. This is cheaper, but glyph positions, justification and kerning will drift from the hit-test geometry.
  - Effects `DR` draws (shadows, WMF/EMF via SVG) need their own work. Unsupported effects can come from `skipped_effects` (`DL/skipped_effects.rs`, with a `CANVAS` profile used by `EditSessionCore::display_canvas_skipped_effects`).
- **Hybrid.** Keep `DR` bitmaps for pages that are not being edited, for full fidelity, and canvas-paint only the page under the caret. This is more complex because the two renderers may disagree visibly when switching.
- **GPU scene.** `compose::gpu_view` + `zgx_gpu::viewport::Viewport` (`Z/compose.rs:3510`) gives full wgpu control. Offlet would write glyph rasterisation itself, which is overkill.

### 3.8 Threading model this implies

- `EngineSession` is `!Send`, and Offlet today renders on a worker thread with a `Send + Sync` `Document` (`src/docx/render.rs:34`).
- Option A: own the engine on the UI thread. It is simplest, but a full relayout blocks input. Mitigate with `begin/resume_region_layout` stepping and `set_display_window`.
- Option B: a dedicated engine thread that owns `EngineSession` and receives commands. It replies with changed `DisplayPage`s (plain data, `Clone`, so `Arc<DisplayPage>` works) plus the outline index. The UI thread hit-tests on its copy with the pure `docx_layout::hit` functions. The latency is one round trip per keystroke.
- Choose after the spike measures keystroke cost.

### 3.9 Two host shapes

| | A: drive `EngineSession` + `EditingDoc` + `UndoSession` directly | B: `EditSessionCore` + a vendored one-line accessor |
|---|---|---|
| Edits | typed `EditingDoc` ops and `apply_edits` (all pub) | session JSON methods, which take care of selection, styles (`StyleResolver` from the source package) and suggesting mode |
| Display list | `with_display_list` without copying | needs `pub fn engine(&self) -> &EngineSession` added (patch `DE/session/mod.rs`) via `[patch.crates-io]` |
| Keystroke path | full region pass with measurement reuse (the resident `edit_resident_text` is pub(crate)) | resident `apply_input`/`apply_delete` fast path |
| Styles apply | must build a `StyleResolver` itself (re-exported at `DE/lib.rs:190`) | `apply_paragraph_style` handles it |
| Risk | slower typing on large documents (unmeasured) | maintaining a fork patch; ask upstream to expose it |

Recommendation: start the spike on A, since it uses only public API, measure, and switch to B if typing costs more than about 16 ms on a 50-page document.

---

## 4. Text input in zgx (question 4)

The detail is in **Appendix C**. Summary:

| Need | Works on a custom `canvas(...).focusable(true).on_event(..)`? | API |
|---|---|---|
| Typed text | yes | `InputEvent::Text(String)` after `KeyDown` (`ZD/application.rs:6122-6203`); don't `prevent_default` printable keys |
| IME composition (Telex, pinyin), candidate window | **no**: only zgx `text_input`/`text_area` | `Ui::focused_editor() -> EditorHandle` (`Z/widgets.rs:6674`) gates TSF (`ZD/tsf.rs`, `ZD/text_store.rs`) and IMM32 (`ZD/native_ime.rs:45`); `EditorHandle` can't be built outside zgx |
| IME workaround | hidden or over-the-spot `text_area` proxy at the caret, mirroring the current paragraph, with the diff applied to the document; preedit read via `NodeHandle::editor()` → `editor.borrow().preedit()` / `preedit_clauses()` (`Z/text_edit.rs:135,2240`) | the pattern already exists in `src/xlsx/grid.rs:396-442`, `src/xlsx/entry.rs` |
| Proper IME | fork `zgx-desktop` to add a text-input-client trait in place of `Option<EditorHandle>` in `TextStore` and `sync_ime_area`/`sync_ime_cancellation` (`ZD/application.rs:2935,3862`) | see Appendix C §b |
| Clipboard text/HTML/image | yes | `PlatformService`: `clipboard_text`, `set_clipboard_text`, `clipboard_html`, `set_clipboard_rich_text`, `clipboard_image`, `set_clipboard_image`, `set_clipboard_typed_image` (`Z/platform.rs:112`) |
| Clipboard RTF | no | `clipboard-win` (already a dependency; `src/xlsx/html.rs:33` registers "HTML Format" the same way) |
| Caret blink | build it | `Ui::caret_blink_settings() -> Option<CaretBlink{on, off, timeout}>` (`Z/caret_blink.rs:36`) + `tasks().spawn` + `zgx::timer::sleep`; draw the caret as a small overlay `div` so the page canvas isn't redrawn |
| Keys, shortcuts | yes | `KeyDown{key, modifiers, repeat}`, `EventContext::key_code()` (layout-independent), `View::keymap` + `on_action` |
| Pointer, double/triple click, drag | yes | `PointerDown/Move/Up`, `click_count()`, `capture_pointer()` |
| Scroll, zoom | yes | `Scroll`, `Pinch`, `View::zoomable`, `canvas_view` |
| Vector drawing | yes (paths, clips, images, gradients, shadows, text strings) | `zgx::canvas::Canvas` (`Z/canvas.rs:880`); **no glyph-run API**, no transform stack, at most 8 text layers |

Vietnamese caveat: hook-based tools (Unikey, EVKey) send Backspace plus Unicode characters, so they should work through plain `KeyDown` + `Text`. The Windows built-in Vietnamese Telex keyboard is a TSF text service and needs the proxy or the fork. None of this was tested.

---

## 5. Risks and unknowns, ranked (question 5)

1. **No native save for an edited `EditingDoc` (critical).** The writer exists:
   - `write_docx_s13(S13SaveRequest, original) -> bytes`, plus `write_docx_s13_parts_with_report` → `S13SaveReport` (`DP/serializer/s13.rs:117-156`).
   - `EditingDoc::paragraph_save_plan()` (`DE/identity.rs:320`) gives `ParagraphPatchV1` patches for changed source paragraphs. The writer applies these straight onto the source XML span, without the model (`s13.rs:1364-1404`).

   But `S13SaveRequest.document: DocumentBody`, the header and footer entries, the notes and the numbering must still be built from the stories. They are needed for every new paragraph, every "legacy" paragraph a patch can't express, tables, images (media parts and relationships) and whole-part writes. Unknown: how much of the `docx_parse` model has to be produced, and whether the save keeps fidelity on real files. Nothing in Rust does this today, and the JS package does.
2. **Engine access and keystroke cost (high).** `EditSessionCore` hides the display list, and its fast path only emits undocumented `FrameDelta` bytes. `EngineSession`-direct loses the resident fast path. Per-keystroke latency of the full region pass with measurement reuse is unmeasured. Several of the APIs needed are `#[doc(hidden)]` or "not part of the stable API" (`retained_page_display_list`), and the README says "The API can change between minor versions".
3. **IME (high for Vietnamese and Chinese users).** There is no text-input-client API in zgx. The proxy-`text_area` workaround is unproven against Windows Telex reconversion and pinyin candidate placement.
4. **Paint fidelity and performance (medium).** There is no glyph-run drawing in zgx. The outline-path approach is unmeasured on dense pages, which can have 1,000,000 glyphs per page under DR's budget. Offlet must also reimplement effects that `DR` draws, such as shadows, metafiles and crop masks, or fall back to bitmaps for those pages.
5. **Fonts (medium).** `FontRegistry` is crate-private, so the resolution logic in `DX/font.rs` and `DX/render.rs:240-288` has to be copied. CJK needs the `fonts-cjk` feature, which costs size. Measurement and paint must share one `FontStore`.
6. **`!Send` engine (medium).** It forces a UI-thread or single-engine-thread design and changes the current worker-thread renderer.
7. **Feature gaps that are product scope, not risk:** styles create/modify, fields/TOC, shapes and text-box text, bookmarks, inserting notes, creating headers, typed columns, spelling, PDF export, RTF/HTML import.
8. **Unknowns to check during the spike:**
   - Section edits: does a `SetSectionProperties` edit need a rebuilt `region_layout_request`, given that sections come from the package JSON (`DX/render.rs:122-138`)?
   - Images: are inserted images written by `write_docx_s13`, which has no media field?
   - Undo: does `UndoSession` restore the retained layout correctly, so the next relayout is right?

### Suggested spike, to retire risks 1 and 2 together (about 3-5 days, one branch, a throwaway binary under `examples/` or a `#[test]`)

1. Open a real 30-50 page .docx with tables and images: `EngineSession::new`, `seed_from_docx`, the region request with fonts as in `DX/render.rs`, `layout_document_with_regions_retained`, `build_display_list_frame`, `with_display_list`. Log page count and open time.
2. Keystroke loop: 200 times, insert one character with `EditingDoc::insert_text(ctx, Position, "x", FormatPolicy::Inherit)` in the middle of page 10, then `layout_document_with_regions_after_edit` + `build_display_list_frame`. Record p50 and p95. Repeat through `EditSessionCore::apply_input_profiled` with the stage breakdown, using a scratch `[patch]` copy that exposes the engine, to compare A and B.
3. Hit-test round trip: pick 100 random points, call `hit_test_regions`, map `pos` through `geometry_position_outline`, map back with `caret_rect`, and assert the caret lands at the clicked glyph.
4. Save: write the minimal `EditingDoc → S13SaveRequest` mapping for body paragraphs and text runs, with run properties from segment attributes, `paragraph_save_plan()` patches, and the parsed source for everything untouched. Round-trip the edited file:
   - re-open with `Document::open`
   - check the edited text with `paragraphs()`
   - check `SaveReport.structure_dropped` is empty
   - open in Word or LibreOffice by hand

   Then add one inserted paragraph, one table cell edit, one formatting change and one comment.
5. Exit criteria:
   - keystroke p95 under 16 ms (A) or under 8 ms (B)
   - edited body text and formatting save with nothing dropped
   - a written list of model fields the save mapping still lacks

A second, smaller spike (1-2 days) for risk 3: put a transparent `text_area` proxy over a canvas, then type with Windows Vietnamese Telex, Microsoft Pinyin and Unikey. Check that composition appears, the candidate window is placed at the caret, and commits reach the document.

---

## 6. Work tickets (question 6)

Rules:

- Each ticket owns new files under `src/docx/`. Shared files are `src/app.rs`, `src/ui.rs`, `src/format.rs` and `Cargo.toml`. Only T1 and T2 touch them. Later tickets register through the `src/docx/mod.rs` hooks that T2 creates.
- The interfaces in T1 are the contract. Other tickets code against them, with a fixture document where needed.

| # | Ticket | Owns files | Depends on | Notes |
|---|---|---|---|---|
| S | **Spike** (§5) | `examples/docx_spike.rs` (throwaway) | none | **Must come first.** It decides host shape A or B and the threading model. |
| T1 | **Engine host**: open .docx into the engine, font resolution, region request, relayout, display-list access, outline index, page sizes; `DocEngine` API (`open`, `apply(edit)`, `relayout()`, `with_pages`, `hit(page, x, y)`, `caret(loc)`, `rects(range)`, `vertical(pos, dir, goal_x)`) | `src/docx/engine.rs`, `src/docx/fonts.rs`, `src/docx/position.rs` | S | **Must come first** after S. Includes the display pos ↔ `(story, para_id, offset)` mapping via `geometry_position_outline`. Unit tests use a fixture .docx. |
| T2 | **Shell integration**: `Format::Docx` routes to the editor; `App` holds `Option<docx::Editor>`; Save, Save As and close prompts generalised beyond xlsx (`src/app.rs:521-609` is xlsx-only today); shortcut routing in `ui.rs::shortcuts` | `src/app.rs`, `src/ui.rs`, `src/format.rs`, `src/docx/mod.rs` | T1 interface only | **Must come first** with T1. Small. It creates the extension points everyone else uses. |
| T3 | **Canvas painter**: `DisplayList` page to zgx `Canvas` (rect, line, shape, image, decoration, glyph runs via cached outline paths, header/footer/notes, page borders, clips) | `src/docx/paint.rs`, `src/docx/glyphs.rs` | T1 types (can start on `Document::layout` output today) | Parallel. Compare visually against `DR` PNGs. |
| T4 | **Save**: `EditingDoc` to `S13SaveRequest` (body, headers and footers, notes, numbering, relationships, media), `paragraph_save_plan`, atomic write, `SaveReport` warnings | `src/docx/save.rs`, `src/docx/save_model.rs` | T1 | Parallel; **the highest-risk ticket, so start it straight after S** using S's prototype. |
| T5 | **Undo/redo and dirty state**: `UndoSession`, capture mode and barriers (barrier on caret jump, format command, paste), saved-depth tracking like `src/app.rs:503` | `src/docx/history.rs` | T1 | Parallel; small. |
| T6 | **Page view and caret**: scrolling and zoom (port from the current `view.rs`), hit test to selection, drag select with auto-scroll, double/triple click (word/paragraph), arrows, Home/End, Ctrl+arrows, PageUp/Down, `vertical_move`, selection rects overlay, caret blink overlay | `src/docx/view.rs` (rewrite), `src/docx/caret.rs`, `src/docx/navigate.rs` | T1, T3 | On the critical path. Keep the bitmap viewer as a read-only fallback until this lands. |
| T7 | **Typing and IME**: insert/delete, Enter (`split_paragraph`), Backspace/Delete across paragraphs (`merge_paragraphs`), Tab, Shift+Enter (`insert_hard_break`), typing over a selection, the `text_area` IME proxy, preedit drawing | `src/docx/input.rs`, `src/docx/ime.rs` | T6 (caret rect), T5 | |
| T8 | **Formatting toolbar**: B/I/U/S, sub/sup, font, size, colour, highlight, clear; alignment, indent, spacing, line spacing; styles picker (apply existing); bullets and numbering; state from `SelectionContextInfo` (`DE/read_state.rs`) | `src/docx/toolbar.rs`, `src/docx/commands.rs` | T1, T6 | Reuse the widgets from `src/xlsx/toolbar.rs` by moving shared parts into `src/controls.rs`. Coordinate that one file with the xlsx owner. |
| T9 | **Clipboard**: copy as text, HTML and RTF (via `clipboard-win`); paste as text, HTML to `RichRun`, images; cut | `src/docx/clipboard.rs` | T1, T6 | Parallel with T8. |
| T10 | **Find and replace**: `search_text`/`find_text`, case and whole-word filtering on the host, highlight via `range_rects`, replace one or all as one batch of `TextTarget::Range` | `src/docx/find.rs` | T1, T6 | Reuse the UI from `src/xlsx/find.rs`. |
| T11 | **Tables**: insert-grid picker, rows/columns, merge/split, borders/shading, cell selection, context menu | `src/docx/table.rs` | T6, T8 | |
| T12 | **Images**: insert from file or clipboard, resize handles, wrap menu, media parts for save | `src/docx/image.rs` | T6, T4 | |
| T13 | **Review**: Track Changes toggle (suggesting `EditCtx`), accept/reject, comments pane (add, reply, resolve, delete) | `src/docx/review.rs` | T6, T7 | |
| T14 | **Page setup**: margins, orientation and size dialog; page and section breaks; region request rebuild after section edits | `src/docx/page_setup.rs` | T1 | |
| T15 | **Headers, footers and notes editing**: enter a header/footer/note story on double-click, story-aware caret, exit | `src/docx/stories.rs` | T6, T7 | |
| T16 | **Proofing**: spelling engine and dictionaries (Vietnamese, English), squiggle overlay from `range_rects`, context-menu suggestions | `src/docx/spell.rs` | T1 (text and ranges), T6 (overlay) | Parallel after T1; independent of BO. |
| T17 | **Navigation pane and zoom presets**: headings from `headings_json`, page width/one page | `src/docx/nav.rs` | T6 | |

Order:

1. **First:** S, then T1 and T2. T2 can start from T1's interface on day one.
2. **Wave 2, in parallel:** T3, T4, T5 and T16. T4 starts right after S.
3. **Wave 3:** T6, then in parallel T7, T8, T9, T10 and T14.
4. **Wave 4:** T11, T12, T13, T15 and T17.

Out of scope for BO 0.6.0 unless Offlet writes OOXML itself or works upstream:

- styles create/modify
- fields and TOC
- shapes and text-box text
- bookmarks
- inserting footnotes
- creating headers
- typed columns
- PDF export
- RTF/HTML import beyond the clipboard

Track these as separate epics, each with its own spike.

---

# Appendix A: WordCraft feature inventory


Repo: github.com/storytold/wordcraft, read at commit `13bc52a9c6c81f16a0f9deaa1e7c3a92da9ccae3` (HEAD on 2026-12-09).
Raw files read via `gh api .../contents/<path>?ref=<sha>`, cached in `%TEMP%\offlet-spec\wordcraft\`.
WordCraft's stated parity target: "Microsoft Word (Microsoft 365) for Mac 16.113.4". Stage: **alpha** (docs/roadmap.md, docs/target-app-parity.md).

## How to read the statuses

- **done / partial / missing / planned** is my mapping of WordCraft's own marker, which is quoted next to it. WordCraft's markers are: the generated checklist's **Live** or **Missing** (a command id exists or doesn't), `✅ / 🟡 / ❌` in layout-parity.md and file-format-parity.md, and prose words like "landed", "Missing:", "partial" and "placeholder" in target-app-parity.md and gaps.md.
- **"Live" means only that a command id is registered.** It says nothing about depth. For depth, the Area % column quotes the "Parity" figure from docs/target-app-parity.md § Feature areas (re-measured 2026-11-28; WordCraft calls these estimates).
- Abbreviations for sources:
  - **PC**: docs/parity-checklist.md, generated by `cargo xtask parity` from **CAT** (crates/engine/src/catalog.rs, `CATALOG` = `Tab|Group|Feature|command id`, 529 entries).
  - **TAP**: docs/target-app-parity.md § Feature areas.
  - **GAPS**: docs/gaps.md § Ranked, with the gap number.
  - **RM**: docs/roadmap.md § Milestones.
  - **README-W**: README.md § What works today.
  - **UI / TY / LP / FF**: docs/ui-parity.md, docs/typing-parity.md, docs/layout-parity.md § Checklist, docs/file-format-parity.md (§ Formats or § DOCX in depth).

## Headline numbers (the docs disagree with each other)

- PC: "**517 of 529 catalog features have commands (97.7%)**". Missing are 12 features (headless: "window 3, os 8, engine-gap 1"). The missing list is: Dictate, Online Pictures, 3D Models, Screenshot, Get Add-ins, Online Video, Ink Equation (×2), Ink to Math, Translate, Block Authors, and Read Mode › Layout.
- TAP headline says "510 / 522 (97.7%)" (as of 2026-11-28). The checked-in PC at this SHA says 517/529. PC is newer.
- Command counts differ by source. README says "422 commands". TAP says "678 distinct engine command ids (+ `ui.*` commands in the front end)".
- Readiness (TAP): "Ready for real work ~63%", "Mainstream practitioner ~56%", "Essentials user ~62%".
- The ROADMAP.md § Features table is the older 2026-10-10 set of per-area percentages. TAP holds the newer ones, and those are used below.

---

## 1. Text and character formatting

Area %: TAP "Character and paragraph formatting" **84%**. Missing there: "stylistic-set options in the Font dialog's Advanced tab".

| Feature | Status | Source / quote |
|---|---|---|
| Font, size, grow/shrink, bold, italic, underline, double underline, underline colour | done (Live) | CAT Home›Font (`format.font`, `format.size`, `format.growFont`, `format.underline`, `format.doubleUnderline`, `format.underlineColor`…) |
| Strikethrough, double strike, sub/superscript, small caps, all caps, hidden | done (Live) | CAT Home›Font. LP: Small Caps "80% of the size rounded to the half point… ✅" |
| Outline, shadow, emboss, engrave (legacy effects) | done (Live / ✅) | CAT. FF DOCX: legacy font effects "Drawn on screen and in PDFs as Word's PDFs show them (#2534)" ✅/✅ |
| Text effects and typography / WordArt text effects | done (Live / ✅) | CAT `format.textEffects`. FF: `w14:textFill/textOutline/shadow/glow/reflection` ✅, but "`w14:scene3d`/`w14:props3d` dropped" |
| Highlight, font colour, character shading, character border | done (Live) | CAT. README-W: "highlight, colours, character spacing" |
| Character spacing, scale, position | done (Live) | CAT `format.spacing/scale/position` |
| Kerning | done (✅) | LP: "Kerning only where Kerning for fonts asks for it (`w:kern`…)" ✅ |
| OpenType ligatures | partial (🟡) | LP 🟡: "Without the property WordCraft keeps drawing standard and contextual ligatures, while Word draws none" |
| Change Case, Clear Formatting, Format Painter, Set As Default | done (Live) | CAT `format.changeCase`, `format.clear`, `edit.formatPainter`, `format.setDefault` |
| Font dialog | done (Live) | CAT `format.fontDialog`. UI modal dialogs list "Font" |
| Phonetic Guide (ruby), Enclose Characters, Emphasis Mark | done (Live) / partial layout | CAT `format.phonetic`, `format.enclose`, `format.emphasisMark`. TAP: "Phonetic Guide (#288), Enclose Characters (#297)". LP "Ruby / phonetic guide, enclose characters, combined characters" 🟡: "enclose and combined characters missing". This contradicts TAP, which says Enclose Characters landed. |
| Two lines in one / horizontal in vertical (`w:eastAsianLayout`) | partial | FF ✅/✅ round-trip, "Not laid out yet: the text shows as ordinary text" |
| `w:fitText` | missing (❌/❌) | FF DOCX in depth |
| Kashida justification | missing (❌) | LP: "no kashida in `crates/layout`" |
| Missing fonts / substitution (Aptos etc.) | partial (🟡) | LP "Default font metrics" 🟡. TY Known gaps: "Aptos isn't installed outside Office… drawn in Inter… wider, so lines wrap earlier" |

## 2. Paragraph

Area %: same TAP row as section 1 (**84%**).

| Feature | Status | Source / quote |
|---|---|---|
| Alignment (left/center/right/justify/distributed) | done (Live) | CAT Home›Paragraph. LP "Distributed / Thai distributed" 🟡 ("the rest of the layout untested") |
| Indents (incl. hanging, draggable on ruler), spacing before/after, line spacing | done (Live); layout 🟡 | CAT `para.indent`, `para.lineSpacing`, `para.hangingIndent`. UI Rulers 92%. LP "Line spacing… contextual spacing" 🟡 |
| Tabs (left/center/right/decimal/bar, leaders), Tabs dialog | done (Live); layout 🟡 | CAT `para.tabs`. LP Tabs 🟡: "Bar tabs untested". Positional tabs `w:ptab` FF ✅/✅ |
| Borders, shading, horizontal line | done (Live) | CAT `para.borders`, `para.shading`, `insert.horizontalLine` |
| Keep with next, keep lines together, page break before, widow/orphan | done (Live / ✅) | CAT. LP ✅ |
| Outline level, RTL/LTR direction, Asian Typography tab | done (Live) | CAT `para.outlineLevel`, `para.rtl`, `para.asianTypography`. TAP: "Asian Typography tab (#323) landed" |
| Paragraph dialog, Set As Default | done (Live) | CAT `para.dialog`, `para.setDefault` |
| Sort paragraphs | done (Live) | CAT `para.sort`. UI § Paragraph Sort selection (refuses section-break / content-control boundaries) |
| Drop cap | done (Live / ✅) | CAT `insert.dropCap`. LP "Drop caps… ✅ 2026-10-17" |
| Hyphenation (auto, zone, caps, limit, manual) | partial (🟡) | CAT `layout.hyphenation`. LP 🟡: "English, Polish, Portuguese, Italian and German patterns… other languages use the English patterns" |
| Bidi paragraphs, mixed direction | partial (🟡) | LP 🟡 (#207, #362). TAP RTL row 58% |

## 3. Styles

Area %: TAP "Styles and themes" **77%**. Missing there: "style separators, linked-style edge cases; Word ships 11 Quick Style sets plus dozens of themes, we ship our own smaller set".

| Feature | Status | Source / quote |
|---|---|---|
| Styles gallery (live preview), Normal/Heading 1–3 quick apply | done (Live) | CAT Home›Styles `para.style`, `para.heading1`… README: "the Styles gallery previews styles live" |
| Create / Modify / Update to Match / Delete style | done (Live) | CAT `styles.create`, `styles.modify`, `styles.updateToMatch`, `styles.delete` |
| Styles pane, Apply Styles, character styles | done (Live) | CAT `styles.pane`, `styles.apply`, `format.charStyle` |
| Style Inspector | done (Live, "landed (#236)") | TAP |
| Manage Styles | done ("landed (#270, #323)") | TAP. RM M2 still lists it as an exception, which is older text |
| Style sets, themes, theme colours/fonts, paragraph spacing presets, effects | done (Live) | CAT Design›Document Formatting. TAP: "Design › Paragraph Spacing presets update built-in paragraph styles (#1913)" |
| Normal template / Set As Default for new documents | done | GLOSSARY § Formatting defaults. CAT `styles.setDefault`, `design.setDefault` |
| Style separators | missing | TAP Styles row: "Style separators still missing" |

## 4. Lists

Area %: TAP "Lists" **78%**. Missing there: "Define New Multilevel List dialog depth, list styles, legal numbering edge cases". The 2026-11-28 note says "No change".

| Feature | Status | Source / quote |
|---|---|---|
| Bullets, numbering, multilevel, library | done (Live) | CAT `para.bullets`, `para.numbering`, `para.multilevel`, `list.multilevelPreset` |
| Define New Bullet / Number Format / Multilevel List | done (Live), dialog depth partial | CAT `para.defineBullet`, `para.defineNumber`, `list.define`. TAP: dialog depth missing |
| Restart, Set Numbering Value, Change List Level | done (Live) | CAT |
| List AutoFormat as you type (`* `, `1. `, `a) `…), Enter/Backspace/Tab behaviour | done (pinned by tests) | TY § Lists (table of keystrokes → Word result → test name) |
| Heading-linked numbering ("1 / 1.1 / 1.1.1") | done | TY § Lists |
| Number formats (decimal, roman, CJK, ①…⑳, legal…) | done (✅) | LP "List labels: number formats…" ✅ |
| List styles | missing | TAP Lists row ("list styles") |

## 5. Tables

Area %: TAP "Tables" **78%**. Missing there: "splitting or erasing around vertically merged cells, nested-table polish". Open critical bug: "Convert Text to Table drops section breaks (#5548, critical)".

| Feature | Status | Source / quote |
|---|---|---|
| Insert table (grid/dialog), Quick Tables, Draw Table, Eraser | done (Live) | CAT Insert›Tables, Table Layout›Draw. RM M5: "Draw Table and Eraser (#303)" |
| Excel Spreadsheet insert | Live (depth not documented) | CAT `insert.spreadsheet` |
| Insert/delete rows/columns/cells, merge/split cells, split table | done (Live) | CAT Table Layout›Rows & Columns, Merge |
| AutoFit, row height, column width, distribute | done (Live); layout 🟡 | CAT. LP "autofit to contents/window…" 🟡 ("once (not live as you type)") |
| Cell alignment, text direction, cell margins | done (Live) | CAT. TAP: "cell text direction landed (#245)", "Cell Margins opens an editable dialog… (#1960)" |
| Table styles (built-in, custom, new/modify/delete), style options, borders, border painter, shading | done (Live) | CAT Table Design. FF: custom table styles round-trip (#256) |
| Sort, repeat header rows, convert to/from text, formula | done (Live) | CAT Table Layout›Data. UI: Table Sort "refuses a table containing vertically merged cells" |
| Rows split across pages, header rows repeat, Can't Split | partial (🟡) | LP "Tables: row heights… rows split across pages…" 🟡 |
| Floating tables (`w:tblpPr`) | partial (🟡) | LP 🟡 (#137) |
| Nested tables | partial (🟡) | LP: "render; polish missing". TAP: "tables nested 18 deep at most" (docx keeps 24) |
| RTL tables | partial (🟡) | LP Bidi row (#362) |
| On-page manipulation (drag borders, resize handle, "+" buttons, move handle, select cells) | done (95%) | UI "Tables on the page…" row: 95% |
| Tracked row/column deletion | missing | TY § Track Changes: "WordCraft has no tracked row or column deletion, `w:trPr/w:del`" |

## 6. Images and shapes

Area %: TAP "Pictures, shapes, text boxes, WordArt" **64%**. Missing there: "text in a freely rotated text box, shape effects, online pictures, screenshot". GAPS #10 adds "WordArt 3-D effects and connector routing around shapes".

| Feature | Status | Source / quote |
|---|---|---|
| Insert picture (PNG, JPEG, GIF, WebP, BMP, TIFF, WMF/EMF/EMF+) | done (✅) | FF § Formats "Pictures for Insert › Picture…": "Not yet: SVG, ICO, HEIC" |
| Picture Format: crop, size, rotate, corrections, colour, artistic effects, transparency, remove background, compress, change/reset, styles, border, alt text | done (Live) | CAT Picture Format. README-W Objects |
| Shapes, text boxes, linked text boxes, Align Text, text direction | done (Live / ✅) | CAT `insert.shape`, `insert.textBox`, Shape Format›Text. LP "Text boxes, overflow, linked text boxes" ✅ |
| Shape fill (solid, gradient), outline, Format Shape pane | done (Live); fills 🟡 | CAT. LP "Shape fills: gradients and transparency" 🟡 |
| Shape effects | Live, depth missing | CAT `shape.effects` Live. TAP/GAPS #10 list "shape effects" as missing. Ambiguous: the command exists but the effects are not described as done |
| WordArt (quick styles, text fill/outline, transform) | done (Live) | CAT Shape Format›WordArt Styles. GAPS #10: "WordArt effects and warps and glued connectors landed, #416". The UI calls it "Decorative Text" (docs/feature-names.md) |
| Wrap: square, top-bottom, behind, in front | done (✅) | LP ✅ |
| Wrap: tight, through (contour) | partial (🟡) | LP 🟡 (#354) |
| Floating placement relative to page/margin/column/etc. | done (✅) | LP ✅ (#136) |
| Free rotation and flips | partial (🟡) | LP "Rotated objects and text" 🟡 (#332). Text in a rotated text box is not editable (GAPS #10) |
| Group, Selection pane, align, bring forward/send backward | done (Live) | CAT Layout›Arrange. TAP: "Group (#267, #323)… landed" |
| Drawing canvas | done (Live), partial interaction | CAT `insert.canvas`. TAP: "members edited by command, not yet dragged inside the canvas" |
| Icons | done | RM M3: "icons done (#309)" |
| Charts (WordCraft's own) / SmartArt ("Diagram") | partial | TAP Charts row **30%**: own charts and SmartArt editable; "charts from Word are drawn (#292) and kept on save (#319) but stay read-only". GAPS #13 |
| Online Pictures, Screenshot, 3D Models, Online Video | missing (PC Missing) | PC § Missing › Insert. FF: 3D models "Dropped on read, not preserved on save" |
| OLE objects | partial (🟡 read / ✅ write) | FF: "Shown as their picture… Can't be opened or edited" |
| Native Word ink (InkML) | partial (🟡/🟡) | FF. GAPS #2 |

## 7. Page layout and sections

Area %: TAP "Page layout and sections" **74%**.

| Feature | Status | Source / quote |
|---|---|---|
| Margins, orientation, size, Page Setup dialog, Set As Default | done (Live) | CAT Layout›Page Setup |
| Columns, column breaks, balancing | done (✅) | LP "Columns, column breaks, separators, balancing" ✅. TAP: "newspaper columns balance (#353, #6821)". **Conflict:** RM M4 still says "done except column balancing, group", which is older text |
| Section breaks (next/continuous/even/odd) | done (✅) | LP ✅. CAT `layout.break` |
| Line numbers | done (✅) | LP ✅. FF `w:lnNumType` ✅/✅ |
| Vertical alignment | done (✅) | LP ✅ (#1320) |
| Page borders, page colour, watermark | done (✅) | LP ✅. CAT Design›Page Background |
| Gutter, mirror margins | partial (🟡) | LP: "book fold missing" |
| Document grid | partial (🟡) | LP (#391, #401) |
| Section text direction (vertical sections) | done (✅) | LP "Vertical text (`tbRl`)…" ✅. FF ✅/✅ (#491) |
| Fit One Page | done (Live) | CAT `layout.fitOnePage` |
| Compatibility modes (`w:compat`) | partial (🟡) | LP 🟡. GAPS #4 "Pagination differs from Word" |
| Page-by-page comparison with Word | missing (❌) | LP last row ❌ |

## 8. Headers and footers

Area %: TAP "Headers, footers, page numbers, fields" **74%**.

| Feature | Status | Source / quote |
|---|---|---|
| Header/Footer galleries, edit/remove, close, page numbers, Format Page Numbers | done (Live) | CAT Insert›Header & Footer |
| Different first page, odd & even, link to previous | done (Live / ✅) | CAT `layout.differentFirstPage`, `layout.differentOddEven`, `layout.linkToPrevious`. LP ✅ |
| Header & Footer tab: prev/next section, header from top | done (Live) | CAT Header & Footer›Navigation/Position |
| Double-click margin to edit | done (95%) | UI "Headers and footers on the page" row |
| Body pushed by tall header/footer | done (✅) | LP "Body top below a tall header…" ✅ |
| Three-column preset (editable table cells) | done | ROADMAP.md / GAPS "Three-column preset update" (#2197) |

## 9. Footnotes and endnotes

Area %: TAP "Footnotes and endnotes" **60%**. Its 2026-11-28 note: "No change: small fixes only".

| Feature | Status | Source / quote |
|---|---|---|
| Insert footnote/endnote, next footnote, show notes, Footnote Options dialog | done (Live) | CAT References›Footnotes. TAP: dialog "below text, end of section, number format, start at, restart each section or page, custom mark, convert (#385)" |
| Footnote layout at page bottom, endnotes at end | partial (🟡) | LP "Footnotes at the page bottom…" 🟡 |
| Long notes continuing onto the next page | **conflicting** | TAP and LP: "long notes continue onto the next page under the continuation separator (#352)". RM M6: "footnote continuation missing". roadmap.md § Alpha gate: "long footnotes don't continue (gap #4)". ROADMAP.md § Upcoming #5 lists "footnote continuation" as to-do. The newer TAP and LP say it landed |
| Note separators round-trip | done (✅/✅) | FF DOCX "Footnotes, endnotes, comments" |

## 10. Fields and TOC

Area %: TAP "References (TOC, citations…)" **65%**. Fields share the headers/footers row at **74%**: "Field coverage is a subset of Word's ~90 field codes".

| Feature | Status | Source / quote |
|---|---|---|
| TOC insert/update/remove, Add Text, custom TOC | done (Live) | CAT References›Table of Contents. TAP: TOC switches "`\o \u \t \f \n \p \h`" honoured. RM: "TOC fields" |
| Field dialog, Insert Field, Quick Parts, AutoText, Document Property, Date & Time | done (Live) | CAT Insert›Text. TAP: "a Field dialog (#5062)" |
| Show/toggle/edit field codes, lock/unlock/unlink, next/prev field, Update Fields | done (Live) | CAT Editing›Fields, `references.updateFields`. TAP "(#349)" |
| PAGE, NUMPAGES, SECTIONPAGES, PAGEREF, STYLEREF, SEQ, REF | done (✅) | LP Fields rows ✅ |
| `\* DollarText`, `\* Hex`, `\* ArabicDash` | partial (🟡) | LP |
| Unevaluated field codes | kept with cached result | FF: "Field codes Word supports but we don't evaluate keep their cached result" |
| Cross-references, bookmarks, hyperlinks | done (Live) | CAT Insert›Links. TAP: "cross-references to real bookmarks (#227)" |
| Captions, table of figures, index, table of authorities | done (Live) | CAT References›Captions/Index/Table of Authorities |
| Citations and bibliography (12 styles), Manage Sources, Zotero | done (Live) | TAP: "All 12 of Word's bibliography styles (#383)". Open bug: "inserting a citation mid-paragraph deletes the rest of it (#7045, critical, open)" |
| EndNote/Mendeley desktop integration | missing | GAPS #15 |
| Legacy form fields (`w:ffData`) | **conflicting** | FF DOCX in depth has two rows: 🟡/✅ ("Not yet: filling them in") and ❌/❌ |
| Content controls (`w:sdt`) | done | GAPS #5: "Content controls landed (#381)". FF ✅/✅ |

## 11. Comments

Area %: TAP "Review" **72%**, shared with track changes. Missing there: "insert/delete balloons, Translate, Block Authors, modern comment threads/mentions".

| Feature | Status | Source / quote |
|---|---|---|
| New/delete/delete all/delete resolved, prev/next, show comments, resolve, reply | done (Live) | CAT Review›Comments. ROADMAP.md header: "Delete All Comments in Document and Delete All Resolved Comments, #7818" |
| Margin balloons and Comments pane | done | README-W Review. UI Task panes row 75% |
| DOCX `commentsExtended` / `commentsIds` / `commentsExtensible` | done (✅) | FF DOCX "Footnotes, endnotes, comments" |
| Modern comment threads / @mentions | missing | TAP Review row |

## 12. Track changes

Area %: TAP "Review" **72%**.

| Feature | Status | Source / quote |
|---|---|---|
| Track Changes on/off, Display for Review, Show Markup, Reviewing pane, Track Changes Options | done (Live) | CAT Review›Tracking |
| Accept/Reject (one, all), prev/next change | done (Live) | CAT Review›Changes. GAPS small follow-ups: "The ribbon's Accept and Reject buttons only open their menus" (Word's split button is missing) |
| Tracked insert/delete incl. paragraph marks | done | TAP (#125, #244). TY § Track Changes |
| Formatting revisions (`rPrChange`, `pPrChange`…) | done ("landed (#41)") | TAP, FF ✅/✅, RM M7. TAP also says "Lowered: … confirmed by source (no `rPrChange` anywhere)", which contradicts its own #41 sentence (stale text) |
| Move tracking (`w:moveFrom/moveTo`) | **conflicting** | TAP, GAPS #5 and FF say "Moves (#400): … recorded on a tracked cut and paste". Still missing per GAPS #5: "drag-and-drop moves (no text drag yet)". RM M7 says "move tracking… missing" and TY Known gaps says "Moving paragraphs with Track Changes on isn't recorded as a tracked move" (applies to Alt+Shift+Up/Down) |
| Deletions in balloons | partial | TAP: "Show revisions in balloons takes tracked deletions… into 'Deleted: …' balloons". Insert/delete balloons are listed as missing |
| Compare / Combine | done (Live), with bugs | CAT Review›Compare. TAP: "Compare still loses content in several cases (#6273, #5571, #3749, open)" |
| Restrict Editing | done (Live) | CAT `review.restrict`. FF `w:documentProtection` ✅/✅ (#412) |
| Block Authors | missing (PC Missing, reach: os) | PC |
| Tracked Change Case | differs | TY: "**Differs:** WordCraft records the changed letters as a tracked deletion… and insertion" |

## 13. Find and replace

Area %: TAP "Typing, selection, clipboard, undo, find/replace" **85%**.

| Feature | Status | Source / quote |
|---|---|---|
| Find (Navigation pane search), Find Next/Previous, Replace, Replace All, Go To | done (Live) | CAT Home›Editing. UI revision (#712): "Ctrl+F and Home › Find open only the Navigation pane… Find and Replace is one dialog with Find, Replace and Go To tabs" |
| Advanced Find | done ("landed (#234)") | TAP |
| Wildcards, `^` special codes | done | TY § Finding smart-quoted text / Replacing with a typed quote |
| Regular expressions (beyond Word) | done | UI § Find and Replace: regular expressions (#4177): capture groups `$1`, `${name}`, `\1`… |
| Smart-quote-insensitive find | done | TY § Finding smart-quoted text (#5388) |
| Select Similar Formatting, Select Objects | done (Live) | CAT `select.similar`, `select.objects` |

## 14. Clipboard

Area %: same TAP row (**85%**). Its note: "the port broke… PopClip copy and paste (#7712); pasting JPG pictures can freeze the UI (#7137)".

| Feature | Status | Source / quote |
|---|---|---|
| Cut/Copy/Paste, Keep Text Only, Merge Formatting, Paste Special | done (Live) | CAT Home›Clipboard. TAP: "Paste Special (#235)" |
| Copy/Paste Formatting, Format Painter | done (Live) | CAT. TY § Paste |
| Clipboard pane | done ("landed (#264)") | TAP |
| Spike / Insert Spike | done (Live) | CAT Editing›Keyboard |
| HTML/RTF on the system clipboard (copy and paste) | done, with exceptions | GAPS § By kind: "Copy puts HTML and RTF beside the text… RTF is written on Windows, macOS and Wayland, while an X11 copy still carries text and HTML only". Equations copy as MathML (#816, #1297) |
| Paste Options button after paste | missing | GAPS § By kind: "still missing: the Paste Options button after a paste" ("separate PR #2599") |

## 15. Proofing (spelling, grammar, language)

Area %: TAP "Proofing" **52%**.

| Feature | Status | Source / quote |
|---|---|---|
| Spelling as you type, Spelling & Grammar (F7) task pane | done (Live) | CAT `review.spelling`. TY § Spelling as you type (#1552). UI § Spelling and grammar correction |
| Grammar | partial | TAP: "rule-based grammar". GAPS #8: languages without built-in proofing have "none of them has grammar rules" |
| Built-in languages | partial | GAPS #8: "Built-in proofing covers English, Polish, Portuguese, Italian, Croatian, Turkish, Russian, Czech, Indonesian and Spanish only". Bulgarian and German have hyphenation only. Word has ~50 |
| Per-run proofing language, Set Proofing Language, Language packs, custom dictionary | done | GLOSSARY § Languages and proofing. CAT `review.language`. TAP: "Language packs in Options (#5208, #5515)", "custom dictionary persists (#40)" |
| English dialects (SCOWL) | done | TY § English spelling by dialect |
| Thesaurus, Word Count, Read Aloud, Editor | done (Live) | CAT `review.thesaurus`, `review.wordCount`, `review.readAloud`, `review.editor` |
| AutoCorrect / AutoFormat as you type | done | CAT `tools.autocorrect`. TY § AutoCorrect and AutoFormat as you type |
| Translate | missing (PC Missing, reach: os) | PC |
| Accessibility checker, Alt Text | done (Live) | CAT Review›Accessibility. TAP Accessibility **45%** |

## 16. View modes

Area %: TAP "View (modes, zoom, panes, windows)" **70%** (down from 72%). Missing there: "Split, Master Document, Immersive Reader depth". It notes port regressions (#7985, #7988, #8019, #8020).

| Feature | Status | Source / quote |
|---|---|---|
| Print Layout, Web Layout, Draft, Outline, Read Mode | done (Live) | CAT View›Views. UI Web Layout width 95%, Reading Mode 75% |
| Outline view + Outlining tab | done (Live, 13/13) | CAT Outlining. TAP (#493) |
| Focus, Full Screen View | done (85%) | UI "Focus and Full Screen" |
| Immersive Reader | Live, depth missing | CAT `view.immersive`. TAP: "Immersive Reader depth" missing |
| Read Mode › Layout | missing (PC Missing, reach: window) | PC |
| Zoom (dialog, 100%, one/multiple pages, page width, in/out, Ctrl+scroll, pinch) | done (85%) | CAT View›Zoom. UI Zoom row |
| Navigation pane (headings, pages, results) | done (Live) | CAT `view.navigationPane`. UI § Find navigation (#2096) |
| Ruler, gridlines, formatting marks, dark mode | done (Live) | CAT View›Show, `view.marks`, `view.darkMode` |
| Page movement: vertical / side to side | done (Live) | CAT View›Page Movement |
| New Window, Arrange All, Side by Side, Sync Scroll, Switch Windows | partial (60%) | UI Windows row "partial". GAPS #27 |
| Split | Live but placeholder | GAPS #27: "Split is a placeholder". PC counts it as live |
| Master Document / sub-documents | missing | TAP View row. FF "Sub-documents" ❌/❌ |

## 17. File formats

Dimension: ROADMAP.md § By dimension, "File formats 60%". Beta blocker GAPS #1: "DOCX never tested on real-world files".

| Format | Read | Write | Fidelity | Source / quote |
|---|---|---|---|---|
| `.docx` Transitional | ✅ | ✅ | ~65% | FF § Formats: "Word opens our files. Untested on a real-world corpus" |
| `.docx` Strict | ✅ | ❌ | ~60% | FF. Note: this row appears twice in FF (merge duplicates) |
| `.docm/.dotx/.dotm` | ✅ | ✅ | ~65% | FF: "Macros and signatures kept on save (#172); macros never run" |
| Encrypted `.docx` | ✅ | ✅ | ~60% | FF: agile and Standard encryption, "Synthetic files only" |
| `.doc` 97–2003 / `.dot` | 🟡 | ❌ | ~60% | FF. GAPS #14: "`.doc` can't be written" |
| Encrypted `.doc` (XOR/RC4) | 🟡 | — | ~60% | FF. AES-header `.doc` is refused (GAPS #9) |
| PDF export | — | ✅ | ~80% | FF: krilla, selectable text, links, outline, tagging. "No PDF/A option". Strict export (GLOSSARY § Export) |
| PDF open (Reflow) | ❌ | — | 0% | FF. GAPS #23 |
| `.rtf` | 🟡 | 🟡 | ~50% | FF (row duplicated) |
| `.odt` / `.fodt` / `.ott` | 🟡 | 🟡 | ~90% | FF. GAPS #19 "RTF and ODT depth" |
| `.html` | 🟡 | 🟡 | ~65% | FF: "No Word 'Web Page' (with `_files` folder) round-trip" |
| `.mht` | 🟡 | ❌ | ~60% | FF: "Not saved". GAPS #26 |
| Flat OPC `.xml` | ✅ | ✅ | ~65% | FF (#548) |
| Word 2003 XML | 🟡 | 🟡 | ~55% | FF: shapes, text boxes and groups are dropped on write |
| `.txt` | ✅ | ✅ | ~95% | FF: "Word's encoding choice dialog and line-ending options missing" |
| `.md`, `.tex` | ✅ | ✅ | — | FF: "Beyond Word" |
| `.png` page images, `.json` model | — / ✅ | ✅ | — | FF |
| `.wps` / `.wpd` | ❌ | — | 0% | FF: "low value" |
| Spreadsheets as mail-merge source (xlsx/xls/ods/csv) | ✅ | — | ~90% | FF |
| Charts/SmartArt in DOCX | ✅ | ✅ | — | FF: "Drawn from the chart's cached data". Kept on save (#319). The roadmap.md alpha-gate text "charts, SmartArt and OLE dropped silently" is older |

---

## Command catalog (where the feature list lives)

- `crates/engine/src/catalog.rs`: `CATALOG` (529 lines, `Tab|Group|Feature|command id`) maps the target app's ribbon and menu feature names to command ids. A `HEADLESS` table marks the reach of missing features. `parity()` compares the catalog with the live registry and generates docs/parity-checklist.md.
- The command registry lives in `crates/engine/src/cmd.rs` plus `crates/engine/src/cmd/*` (per area: `text/`, `para/`, `table/`, `review/`, `references/`, `objects/`, `view.rs`, `paste.rs`, `find_pattern.rs`, …). Commands are declared as `CommandSpec::new("…")`, with key bindings in `CommandSpec::key` (UI § Keyboard shortcuts).
- Front end: `crates/ui-egui/src/app/command_board.rs` holds "the catalog of commands and their default chords, the per-frame state (enabled, checked, hint)". `crates/ui-egui/src/app/commands.rs` holds the dialogs that commands open. Ribbon tabs are in `crates/ui-egui/src/ribbon/*.rs`. `crates/engine/src/ribbon.rs` handles Customize Ribbon and the QAT.
- `wordcraft-cli commands` / `parity` list the commands. MCP exposes them as `list_commands` / `execute` (README § For agents).

## Architecture points relevant to an editor host

Sources: docs/architecture.md § Layers / § Data flow, GLOSSARY.md, docs/typing-parity.md, docs/layout-parity.md.

1. **Layered Rust workspace**, enforced by `cargo xtask layers`: geom (L0); `doc` and `fonts` (L1); `docx`, `docbin`, `formats` and `layout` (L2); `pdf` and `render` (L3); `engine` (L4); `mcp` (L5); `ui-egui` (L6). Crates below L6 "may not depend on UI toolkit or windowing crates", so the engine is UI-agnostic and the front end is "swappable" (README § Architecture).
2. **Document model** (`doc`): "stories, paragraphs, runs, tables, sections, styles, numbering, fields, notes, comments, revisions and equations; edit primitives and bidi". The model is format-neutral. Readers and writers map DOCX/ODT/RTF/etc. onto one `doc::Document`, and there is a `.json` serialisation of it.
3. **Every edit is a command id** run through `Session::run`. Ribbon, shortcuts, command search, CLI, control channel and MCP "all dispatch by id".
4. **Undo**: `Session::run` "snapshots for undo (blocks are `Arc`-shared, so snapshots are cheap)". This is whole-document snapshots with structural sharing, not an operation log. It also "catches an escaped panic, restoring the document (never-crash standard)". Session modules: `session/history.rs`, `session/snapshot.rs`. TY § Undo pins Word's grouping rules: continuous typing is one step, and no-op commands add no step and keep the redo stack.
5. **Layout** (`layout`): "Paragraph line layout (`para`), page/section flow and table layout, then display-list generation". It is incremental: "an edit relayouts only what changed (1.4 ms on a 188-page document)". `para` owns shaping (HarfRust via `fonts`), breaks, tabs and line geometry.
6. **Hit testing** lives in layout: "hit testing maps points to document positions". LP: inside a ligature, the advance is "shared evenly among the letters' grapheme clusters, mirrored in right-to-left text; a grapheme cluster… is never split".
7. **Caret**: bidi uses a visual caret path in RTL/mixed paragraphs (TY Known gaps). The UI draws the caret with a glide animation (UI caret row).
8. **Rendering**: the display list is painted by `render` (vello_cpu CPU raster, "cached per page, pixel-aligned") onto an egui/wgpu canvas. PDF export walks the same display list.
9. **IME** (TY § Input methods): the engine has `session/ime.rs`. Pre-edit (marked text) is drawn at the caret and never stored in the model. The platform's `DeleteSurrounding` erases like Backspace within the paragraph and joins the open typing undo step. A "replacement epoch" drops compositions when the body is replaced (undo, compare, version restore). Sizes are capped (pre-edit 4000 bytes, commit 64 KiB). Native IME acceptance is still open (#155–#164, roadmap.md M15).
10. **Spelling-while-typing exemption** is a layout input (`LayoutOptions::typing_word`), set by the Session after `text.*` commands (TY § Spelling as you type).
11. **Windows** (GLOSSARY): one document can be shown in several document windows. A Save prompt belongs to the last window showing the document.

## Ambiguities and contradictions noted

- Catalog coverage: PC says 517/529 while TAP says 510/522. Command totals: README says 422, TAP says 678 engine ids.
- Footnote continuation, move tracking and column balancing are "landed" in TAP/LP/GAPS but "missing" in docs/roadmap.md milestones and the alpha gate. The roadmap.md alpha gate is explicitly "Not re-verified" since the craft-ui port.
- docs/ui-parity.md, docs/layout-parity.md and docs/file-format-parity.md contain duplicated table rows with differing values (merge artifacts). Examples: modal dialog count 54/55/56/63 in UI; legacy form fields 🟡/✅ vs ❌/❌ in FF.
- Enclose Characters is "landed (#297)" in TAP but "missing" in the LP ruby row.
- Live commands whose depth the docs call missing: Shape Effects, Immersive Reader, Split ("placeholder").
- TAP percentages are estimates, and the docs say nothing was compared with Word page by page. The craft-ui port regressions (epic #7671, 59 sub-issues, 14 closed as of 2026-11-28) are not reflected in the "Live" counts.

---

# Appendix B: BetterOffice 0.6.0 DOCX editing API inventory


Source root: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Paths below are relative to it.
Abbreviations: `DE` = `betteroffice-docx-edit-0.6.0/src`, `DX` = `betteroffice-docx-0.6.0/src`,
`DP` = `betteroffice-docx-parse-0.6.0/src`, `OD` = `betteroffice-ooxml-diff-0.6.0/src`.

Read-only research. Nothing was compiled or run. The statements come from reading source, doc comments and tests.

## 0. Architecture in one paragraph

`EditingDoc` (DE/lib.rs:820) is a Yrs CRDT document. Each Word *story* (body, a header/footer part, a table cell, a footnote/endnote, a block content control) is one `yrs::TextRef` in the `stories` map. Paragraph marks are "pilcrow" map embeds that carry `paraId`, `pStyle` and the pPr values. Run properties are Y.Text formatting attributes (`bold`, `italic`, `fontFamily`, `fontSize`, `textColor`, ... plus opaque ones). Tracked changes are `ins`/`del` attributes (a suggested deletion keeps the text and adds a `del` attribute) and `pPrIns`/`pPrDel`/`pPrChange`/`rPrChange` values. Comments live in a side `comments` map and are anchored by sticky indexes. Tables, images, fields, content controls, note refs, breaks and drawings are map embeds that count as 1 unit.
`EngineSession` (DE/engine.rs:2549) wraps an `EditingDoc` and adds lowering, measurement, retained layout and display lists. `session::EditSessionCore` (DE/session/mod.rs:85) is the full host facade: `EngineSession` + `UndoSession` + selection + source DOCX bytes. Most of its methods take and return JSON strings, and it is the native twin of the wasm `EditSession`.

## 1. Public editing entry points

### `EditingDoc` (DE/lib.rs, DE/batch.rs, DE/ops/*, DE/format.rs)
- `EditingDoc::new(client_id: u64) -> Self` (lib.rs:877)
- Seeding: `seed_from_docx(document: &EditingDoc, bytes: &[u8]) -> Result<(), String>` (seed.rs:7973), `seed_from_docx_with_generation(doc, bytes, generation: &str)`, `seed_docx_preview(doc, bytes, blocks) -> Result<bool,String>`. `retain_source_docx(bytes)`.
- Story management: `create_story(...)`, `create_story_with_paragraph_id(...)`, `seed_story(...)`, `delete_story(&str)`, `story_len`, `paragraphs(story) -> Vec<ParagraphSnapshot>`, `story_segments`, `story_segment_units`, `list_stories() -> ListStoriesResponse` (stories.rs:235).
- **Versioned batch API** (batch.rs):
  ```rust
  pub fn apply_edits(&self, request: &EditRequest, history: &UndoSession)
      -> EditResult<Result<EditApplication, EditRefusal>>            // batch.rs:3553
  pub fn validate_edits(&self, request: &EditRequest)
      -> EditResult<Result<EditValidation, EditRefusal>>             // batch.rs:3511
  pub fn settle_revisions(&self, accept: &[RevisionId], reject: &[RevisionId], history: &UndoSession)
      -> OpResult<Result<Vec<RevisionId>, EditRefusal>>              // batch.rs:3736
  pub fn version(&self) -> DocumentVersion                           // lib.rs:1038
  ```
  `EditRequest { expect_version: DocumentVersion, source: EditSource{Host|Agent}, history: EditHistory{Separate|None}, steps: Vec<EditStep> }`, also `EditRequest::from_json`.
  `EditStep { operation: EditOperation, expect: Option<EditGuard{text}>, suggest: Option<EditSuggestion{author,date}> }`.
  Each step resolves against `expect_version`. The whole batch is staged on a private clone and then adopted as one transaction (one undo step under `Separate`), or nothing changes and an `EditRefusal { version, failure: EditFailure{code, reason, step_index, conflicting_step_index, target, message} }` comes back.
  Reads that go with batches: `read_paragraphs(&ReadParagraphsRequest)`, `read_stories`, `find_text(&FindTextRequest) -> Result<FindTextResponse, EditRefusal>` (target.rs:1695).
- **Direct (immediate, non-versioned) ops on `EditingDoc`**. They take `&EditCtx` and story-global `Position`/`StoryRange`:
  - text (ops/text.rs): `insert_text(ctx, Position, &str, FormatPolicy)` :392, `delete_range(ctx, StoryRange)` :521, `replace_range(ctx, StoryRange, &str)` :608, `replace_range_rich(ctx, StoryRange, Vec<RichRun>)` :751, `insert_hard_break` :872, `insert_tab` :908
  - paragraph (ops/paragraph.rs): `split_paragraph(ctx, Position, ..) -> SplitReceipt` :401, `merge_paragraphs(ctx, para_id, MergeDirection)` :532, `set_paragraph_attrs(ctx, &ParaSelector, &ParaAttrDelta)` :692, `restyle_paragraphs(ctx, sel, style_id, &StyleResolver)` :702, `add_tab_stop`/`remove_tab_stop` :801/:827, `increase_indent`/`decrease_indent` :851/:874, `set_paragraph_default_format` :903, `apply_paragraph_style` :936, `set_paragraph_attr(para_id, key, Any)` (lib.rs:1698)
  - format (format.rs): `toggle_format[_keeping](ctx, StoryRange, SimpleFormat)` :1296/:1308, `format_range[_keeping](ctx, StoryRange, &InlineFormatDelta)` :1379/:1391, `set_hyperlink(ctx, StoryRange, Option<Any>)` :1544, `clear_formatting[_keeping](ctx, StoryRange)` :1629/:1636
  - tables (ops/table.rs): see §6
  - embeds (ops/embed.rs): `insert_embed(ctx, Position, kind, payload)` :308, `set_embed_attrs(ctx, Position, entries)` :138, `set_embed_attrs_by_id(ctx, embed_id, entries)` :174, `move_embed(ctx, at, to)` :206, `embed_kind`, `embed_story`
  - review: `accept_change(ctx, &ChangeTarget)` / `reject_change` (ops/resolve.rs:514/:521), `add_comment`, `set_comment_ranges`, `update_comment_metadata`, `resolve_comment`, `comment_anchors` (lib.rs:1733-1936)
  - raw: `apply_raw_ops(story_id, Vec<RawOp>, ctx)` (raw.rs:126)
  - lists: `ensure_list_definition[_after](ctx, story, para_id, ListKind, lead)` (list_definitions.rs:514/:528)
  - content controls: `list_content_controls`, `find_content_controls` (content_controls.rs:1530/:1539), `repeat_control_at` (repeating_controls.rs:125)
  - sections: `list_sections() -> Vec<SectionInfo>` (sections.rs:40), `section_margins_json`/`set_section_margins` (section_margins.rs)
  - misc metadata: `set_document_property`, `set_part_metadata`, `set_style_language`, `patch_style_languages_xml`, `set_header_footer_aliases`
  - CRDT sync: `encode_state_as_update_v1`, `encode_diff_v1`, `apply_update_v1`, `apply_local_update_v1`, `apply_host_update_v1`, `observe_update_v1`
- `EditCtx` (ctx.rs): `{ author, origin: EditOrigin{Local|Agent|Remote|System}, suggesting: Option<SuggestCtx>, now_iso }`. Constructors are `EditCtx::local(author, now)` and `EditCtx::system(now)`, and `.suggesting()` switches the context into track-changes mode. Only `Local` origin enters undo.
- `Receipt { new_para_ids, revision_ids, range: Option<LocRange> }` (op.rs:161). `SplitReceipt { first_para_id, second_para_id, revision_ids }`.

### `EngineSession` (DE/engine.rs:5148)
`new(client_id)`, `doc() -> &EditingDoc`, `doc_epoch()`. Layout: `layout_document_json`, `layout_document_with_regions[_retained]_json`, `begin_region_layout`/`resume_region_layout`, `apply_and_layout(&self, story: &str, expected_frame_epoch: u64) -> Result<Vec<u8>, String>` (:11425), `layout_document_with_regions_after_edit`, `build_display_list_json`/`_frame`, `build_display_pages_frame`, `page_texts_json`, `display_hit_test_regions_json`, `display_vertical_move_json`, `display_range_rects_*`, `resident_caret_snapshot`. Exports: `export_structured_with_pages[_for]`, `export_snapshot_with_pages`, `export_snapshot_with_private_fonts`. It has no edit methods of its own; edits go through `doc()` or `EditSessionCore`.

### `session::EditSessionCore` (DE/session/*.rs). Native host facade with JSON in/out
`EditSessionCore::new(client_id: u64, host: Host)` with `Host::new(clock, entropy, timer)`.
- open: `open_docx(bytes, seed_stories: bool, generation, digest)`, `seed_from_docx`, `open_docx_preview[_with_budget]`, `*_owned` variants (open.rs)
- reads/batch: `version()`, `read_paragraphs_json`, `read_stories_json`, `list_stories_json`, `find_text_json`, `validate_edits_json`, `apply_edits_json(request: &str)`, `search_text`, `headings_json`, `paragraphs`, `story_segments`, `table_payload`, `locate_paragraph` (reads.rs)
- text (text.rs): `insert_text(story, para_id, offset, text, author_name, author_date)`, `edit_text_resident`, `delete_range(story, start_para, start_off, end_para, end_off, author, date)`, `replace_range(..., text, ...)`, `insert_line_break`, `split_paragraph`, `merge_paragraphs`, `toggle_mark(..., mark_json, ...)`, `format_range(..., delta_json, ...)`, `set_hyperlink`, `clear_formatting`, `apply_paragraph_style`, `set_paragraph_attrs(..., attrs_json, ...)`, `next_paragraph_style`, `paragraph_style_numbers`
- input fast path (input.rs): `apply_input(text, expected_frame_epoch) -> Vec<u8>`, `apply_delete(...)`, which act on the session's local selection
- tables (tables.rs), controls/images/breaks (controls.rs), review (review.rs), selection (selection.rs), history (history.rs), metadata (metadata.rs), raw (raw.rs `apply_raw_ops(story, ops_json)`), exports (exports.rs incl. `compare_docx_json`)
- Passing `author_name`/`author_date` as `Some` turns on suggesting mode for that call (`edit_ctx` in args.rs:32).

### `betteroffice_docx::Document` (DX/document.rs)
High-level facade. It edits the parsed model, not the CRDT. `open`, `open_with_limits`, `model()`, `model_mut()`, `paragraphs()`, `paragraph(id)`, `replace_paragraph_text(&mut self, para_id, text) -> Result<Receipt>` (single plain-run paragraphs only, otherwise `Error::UnsupportedParagraphEdit`; suggesting mode is refused), `replace_paragraph_text_at`, `export_structured`, `export_markdown`, `list/find_content_controls`, `save()`, `save_report()`. The crate re-exports `EditingDoc`, `EditCtx`, `Loc`, `StoryRange`, and so on.

## 2. Every `EditOperation` variant (DE/batch.rs:196, `#[non_exhaustive]`, serde tag `op`, camelCase)

Text:
- `InsertText { target: TextTarget, at: TargetEdge{Start|End}, text: String, runs: Option<Vec<TextRun>> }` (exactly one of text/runs)
- `ReplaceText { target: TextTarget, text, runs }`
- `DeleteText { target: TextTarget }`
- `FormatText { target: TextTarget, set: Option<Map>, clear: Option<Value /* "all" | [names] */>, on_unsupported: OnUnsupported{Refuse|Skip} }` (a non-empty range of one paragraph)

Paragraph/structure:
- `InsertParagraphs { target: ParagraphTarget, at: TargetEdge, paragraphs: Vec<ParagraphInput{text|runs, style_id}> }`
- `DeleteParagraphs { story, first_para_id, last_para_id }` (inclusive, contiguous)
- `SetParagraphStyle { target: ParagraphTarget, style_id }` (an existing style, with its pPr and run effects)

Sections:
- `InsertSectionBreakAfter { target: ParagraphTarget, kind: String /* nextPage|continuous|evenPage|oddPage */ }`
- `SetSectionProperties { section: String /* closing paraId or "final" */, properties: Value }`. Allowed keys: `orientation` (portrait|landscape, which also swaps width and height), `pageWidth`, `pageHeight` (integer twips), `margins{top,bottom,left,right,header,footer,gutter}` (integer twips). Any other key is refused (sections.rs ~155-200).

Content controls:
- `SetContentControlText { target: ContentControlSelector{Id{control_id}|Tag{tag}|OoxmlId{ooxml_id}}, text }`

`TextRun { text, marks: Option<Map> }`. The marks/`set` vocabulary is `text_marks_overlay` (format.rs:586): `bold`, `italic`, `underline` (bool or a Word style name, 17 styles), `strike` (bool|sngStrike|dblStrike|noStrike), `verticalAlign` (superscript|subscript; `baseline` is not supported yet), `color` (6-hex or `{themeColor}`), `highlight` (Word palette name; `none` is not supported yet), `fontSizePt` (1-1638, half-point steps), `fontFamily`. Anything else fails with "unknown mark".
`TextTarget` (target.rs:97): `Paragraph(ParagraphTarget{story,para_id})` | `Range(TextRange{story,start:TextPosition{para_id,offset},end,view})` | `Search{text, within: SearchScope{Story{story}|Paragraph(..)}, view}`. Search must hit exactly one exact, case-sensitive, paragraph-local match.
Failure codes (`EditFailureCode`): StaleVersion, MissingTarget, AmbiguousTarget, ContentMismatch, OverlappingSteps, LockedTarget, TrackedRevisionConflict, Unsupported, InvalidStep, LimitExceeded. `EditFailureReason` has 18 content-control and story reasons.

Other operation enums:
- `RawOp` (raw.rs:27), in UTF-16 story indices: `Insert{index,text,attrs}`, `Delete{index,len}`, `Format{index,len,attrs}`, `InsertEmbed{index,kind,payload,attrs}`, `SetEmbedAttr{index,key,value}`, `SetComment{id,ranges,author,date,body}`, `RemoveComment{id}`, `SetRawMark{id,at,assoc,ordinal,xml}`.
- `SimpleFormat` (format.rs:71): Bold, Italic, Underline, Strike, Superscript, Subscript.
- `ChangeTarget` (ops/resolve.rs:52): `Range(StoryRange)` | `Revision(RevisionId)`.
- `ParaSelector` (ops/paragraph.rs:121): `One(id)` | `Many(Vec)` | `Range(StoryRange)`. `MergeDirection`: Forward|Backward.
- `FormatPolicy` (format.rs:784): Inherit | Explicit(attrs) | Plain.
- `Patch<T>`: Keep | Clear | Set(T).

## 3. Position / selection model

- **Story-global**: `Position { story: StoryId, index: u32 }` and `StoryRange { story, start, end }`. The units are **UTF-16 code units, and every embed (pilcrow, table, image, field, ...) counts as 1** (lib.rs:259-262). Ranges are snapped to code-point boundaries (`ops::code_point_range`; tests/code_point_edit_ranges.rs).
- **Paragraph-keyed**: `Loc { story, para, offset }` and `LocRange { start, end }` (op.rs:186). The offset is UTF-16 within the paragraph, in `[0, para_len]`, and `offset == para_len` addresses the paragraph mark. `EditingDoc::locate(&Loc) -> Position`, `loc_at`, `locate_range`, `loc_range_of` (op.rs:332-378). The session JSON API always uses `(story, paraId, offset)` (args.rs `loc_index`).
- **Batch/projection**: `TextPosition { para_id, offset }` is a half-open **UTF-16 offset into the paragraph's projected text** in a view (`EditTextView::Accepted|Original`). Every inline atom (break, image, control, note ref, field, other) is one U+FFFC and tabs are `\t`. The paragraph mark and any block embeds that lead the paragraph are excluded (target.rs:1-8). `ParagraphText.atoms: Vec<TextAtom{offset, kind: AtomKind}>`.
- **Tables**: `TableLocator { story, table_index }` (the ordinal of the table in its parent story), `CellLoc { story, table_index, row, column }` (resolved grid), `TableRange { anchor: CellLoc, head: CellLoc }` (ops/table.rs:38-95).
- **Selection** (session/selection.rs): `set_selection(story, anchor_para, anchor_offset, head_para, head_offset)`, `set_cell_selection(range_json)`, `encode_sticky_position`/`resolve_sticky_position`, `selection_context`, `selection_text_json`. Selections are sticky yrs indexes held outside the doc (`LocalSelection`, `LocalCellSelection`). Single-story only.
- **Story ids** (opaque `String`):
  - body: `"body"`
  - header/footer: `"hf:{relationshipId}"` (header_footer.rs:10). Aliased parts resolve through `header_footer_story(rId)`. `StoryInfo.uses` lists `{section_index, variant}`.
  - footnote/endnote: `"fn:{id}"` / `"en:{id}"` (stories.rs:157-158)
  - seeded table cells: `"{parent}:t{table}:r{row}c{cell}"` (seed.rs:5949), e.g. `body:t0:r1c0`. Cells nest. Cells created after seeding get session-minted ids, so read them from `TableReceipt.created_story_ids`.
  - block content controls: their own child story (`StoryInfoKind::ContentControl`)
  - comments: **comment bodies are not session stories** (stories.rs:11). A comment body is an opaque `Any` in the side map. The structured export uses `"comment:{id}"` as a read-only story name.
  - `StoryInfoKind`: Body, TableCell, ContentControl, Header, Footer, Footnote, Endnote, Other.

## 4. Run formatting: **provided (typed subset) + partial (rest via `other` bag)**

- `InlineFormatDelta` (format.rs:190) has tri-state `Patch` fields: `bold`, `italic`, `underline: UnderlinePatch{style,color}`, `strike: StrikePatch{double}`, `color: ColorPatch{Rgb|Theme}`, `highlight` (name or hex mapped through Word's 16-colour palette), `font_size` (points, written to sz+szCs), `font_family: FontFamilyPatch{ascii,h_ansi}`, `language: LanguagePatch{latin,east_asia,bidi}`, `other: BTreeMap<String, Option<Any>>`.
- Session `toggle_mark` JSON (args.rs:236-303): `bold|italic|underline|strike|superscript|subscript` toggle. `fontFamily|fontSize|color` set.
- `format_range` JSON accepts the keys above plus `other`. **Caps / smallCaps / character spacing / kerning / position / scale / hidden / emboss / imprint / shading / runStyle / textEffect / emphasisMark** have no typed fields. They exist only as story attribute names (`allCaps`, `smallCaps`, `characterSpacing{spacing,position,scale,kerning}`, `hidden`, `runStyle`, ...; list at format.rs:838-868), so they can be written only through `InlineFormatDelta.other`, `RichRun.attrs` or `RawOp::Format`. The batch `FormatText`/`TextRun.marks` vocabulary refuses them.
- `clear_formatting` resets that whole list but keeps hyperlinks and revision stamps.
- `insert_text(..., FormatPolicy::Inherit)` copies the formatting of the neighbouring character.
- Format edits in suggesting mode record `rPrChange`.
- Write-back: DP/serializer/run.rs `serialize_text_formatting` emits w:b, i, caps, smallCaps, strike, dstrike, u, color, highlight, sz/szCs, rFonts, spacing, w, kern, position, vertAlign, shd, vanish, emboss, imprint, outline, shadow, effect, em, lang, rStyle, rtl, snapToGrid, and others.

## 5. Paragraph formatting: **provided**

- `ParaAttrDelta` (session JSON parse in args.rs:319) has typed `alignment`, `lineSpacing`, `lineSpacingRule`, `spaceBefore`, `spaceAfter`, `indentLeft`, `indentRight`, `indentFirstLine`, `hangingIndent`, `bidi`, `tabs: Vec<TabStop{pos,alignment,leader}>` and `defaultTextFormatting`. Any other key goes to the `other` bag: `keepNext`, `keepLines`, `widowControl`, `pageBreakBefore`, `contextualSpacing`, `outlineLevel`, `borders`, `shading`, `numPr`, `spaceBeforeLines`, autospacing, `sectPr`, ... (STYLE_CONTROLLED_PARA_ATTRS ops/paragraph.rs:46; lowering reads keepNext/keepLines/widowControl/pageBreakBefore/borders/shading at bridge/mod.rs:5629-5761). Values are in twips.
- Helpers: `add_tab_stop`, `remove_tab_stop`, `increase_indent`/`decrease_indent` (INDENT_STEP_TWIPS = 720), `set_paragraph_default_format` (paragraph-mark rPr).
- Borders and shading have **no typed API**. They are passed as `other.borders` / `other.shading` maps, which makes them partial.
- Suggesting mode records `pPrChange`.

## 6. Styles: **apply = provided; create/modify = not present**

- Apply a paragraph style: batch `SetParagraphStyle`, `restyle_paragraphs(ctx, sel, style_id, &StyleResolver)` and `apply_paragraph_style` (ops/paragraph.rs:936). Applying resets STYLE_CONTROLLED_PARA_ATTRS and sweeps STYLE_CONTROLLED_MARKS. The session path needs the source package for its `StyleResolver`.
- Character style: only the raw `runStyle` attribute through `other`.
- `next_paragraph_style` gives the style that follows on Enter. `paragraph_style_numbers` tells whether a style numbers the paragraph.
- **Absent**: no style creation, modification or deletion. A grep for `fn *_style` found only `set_style_language` / `patch_style_languages_xml` (style_languages.rs:46/:79), which patch a style's `w:lang`. `S13SaveRequest` has no styles field, and styles.xml is never rewritten apart from that language patch.

## 7. Lists / numbering: **partial**

- `ensure_list_definition[_after](ctx, story, para_id, ListKind{Bullet|Numbered}, lead)` (list_definitions.rs:514) returns the paragraph attrs (`numPr`, `listDef`, ...). The caller then applies them with `set_paragraph_attrs`. A paragraph joins the neighbour's list, or a definition is created under `LIST_DEFINITIONS`: Word default bullets / `decimal,lowerLetter,lowerRoman`, 9 levels.
- `created_list_definitions()` and `list_definition_keys_in_use()` exist. `resolve_list_identity(values) -> ListIdentity{Source{num_id,level}|Created{key,level}}`.
- Level changes go through `numPr.ilvl` in the `other` bag. There is no restart/continue API and no custom numbering-format editor. The numbering part is written back via `S13SaveRequest.numbering` (DP/serializer/numbering.rs).

## 8. Tables: **provided** (ops/table.rs; session/tables.rs)

`insert_table(ctx, Position, rows, columns) -> TableReceipt` :1972, `insert_table_fragment(ctx, Position, &Value)` :2085 + `validate_table_fragment` (clipboard table paste), `insert_row(ctx, &CellLoc, after)` :2328, `insert_column` :2422, `delete_row(ctx, &TableRange)` :2512, `delete_column` :2569, `delete_table` :2616, `merge_cells(ctx, &TableRange)` :2632, `split_cell` / `split_cell_grid(ctx, at, rows, columns)` :2715/:2721, `set_cell_shading(ctx, range, Option<&str>)` :2862, `set_cell_text_format(ctx, range, &patch)` :2880, `set_cell_borders(ctx, range, &borders)` :2917, `set_column_width(ctx, at, twips)` :3012, `set_row_height(ctx, at, twips, rule)` :3054, `set_table_width(ctx, table, twips)` :3087, `set_table_properties(ctx, table, &patch)` :3114, and `table_payload(locator)` to read.
Suggesting mode works for insert_table, insert_row and delete_row (tracked as `trIns`/`trDel`/`tableIns`/`tableDel`). insert/delete column and merge/split take no author argument in the session facade, so they are always direct. The batch API has **no** table operations.

## 9. Images: **provided (inline insert, geometry); anchor/wrap partial**

- `EditSessionCore::insert_image(story, para_id, offset, payload_json, author, date)` (session/controls.rs:14) calls `insert_embed(.., "image", payload)` and defaults `noChangeAspect=true`.
- `set_image_geometry(embed_id, json)` / `set_image_geometry_at(story, para, offset, json)` call `set_embed_attrs`. Payload keys read by lowering (bridge/mod.rs ~2845-2930): `width`, `height`, `transform`, `rId`, `alt`, `title`, `wrapType`, `displayMode`, `cssFloat`, `distTop/Bottom/Left/Right`, `cropTop/Right/Bottom/Left`, `shapeType`, `opacity`, `noChangeAspect`, `horizontalRule`. Resize and wrap type are therefore settable as payload keys. Anchor positioning (positionH/V offsets) has no typed setter.
- `move_embed(...)` moves an inline embed.
- Media bytes: `media_sources`, `media_bytes(token)` and `set_media_tokens` exist. Adding the new image part and relationship at save time is the host's job (see §17).

## 10. Shapes / text boxes: **not present (read/render only)**

Shapes, text boxes, groups, charts, SmartArt and VML seed as opaque embeds (`opaqueDrawing`, `shape`, `textBox`, `chart` with `shapeJson`/`textBoxJson` payloads; seed.rs:3296, bridge/shapes.rs). They are rendered but are **not stories**: there is no text-box story kind, and text ops cannot reach text-box contents. No insert or edit API exists. Only the generic `set_embed_attrs` / `RawOp::SetEmbedAttr` can touch their payload. `insert_watermark(story, para, offset, json)` (controls.rs:201) inserts a `watermark` embed into a header story.

## 11. Sections / page setup: **partial**

- Provided: `InsertSectionBreakAfter`, `SetSectionProperties` (orientation, page size, margins including header/footer distance and gutter; §2), `EditSessionCore::insert_section_break(story, para, offset, "nextPage|continuous|oddPage|evenPage")`, `insert_page_break(story, para, offset)` (`pageBreak` embed), `set_section_margins(section, json)`, `list_sections() -> Vec<SectionInfo{closing_paragraph_id, first_paragraph, last_paragraph, authored, resolved}>`.
- Column breaks: a `columnBreak` embed kind exists but has no dedicated API.
- **Columns, line numbering, page borders, vertical alignment, title page and different odd/even settings are not settable** through typed APIs (`SetSectionProperties` refuses other keys). The only route is raw `set_paragraph_attr(para, "sectPr", ...)`.
- Write-back: DP/serializer/section.rs and section_patch.rs (`SectionEdit`, `SectionEdits`).

## 12. Headers / footers: **edit text = provided; create/link/unlink = not present**

Every text, format, table and image op works on `"hf:{rId}"` stories. `list_stories` reports `part` and `uses{section_index, variant: HeaderFooterVariant}`. Alias groups (`set_header_footer_aliases`) let several rIds share one story. There is no API to add a header/footer part, attach it to a section, toggle first-page/odd-even or unlink from previous. `create_story("hf:..")` makes only the CRDT story; the part and relationship plumbing is host-side.

## 13. Footnotes / endnotes: **edit text = provided; insert/delete note = not present**

`fn:{id}` / `en:{id}` stories take every text op. The `noteRef` embed (payload `footnoteRefId`/`endnoteRefId`) renders as an atom. Separator state is handled by `note_separator_state`/`set_note_separator_state`. There is no `insert_footnote`/`insert_note` (grep confirmed). It could be assembled from `insert_embed("noteRef")` + `create_story("fn:N")`, but the save mapping is host-side.

## 14. Fields / TOC: **not present (preserve + render only)**

`field` embeds keep `fieldData` (source), `instruction`, `displayText`, `fldLock` and `resultProjection`. Lowering evaluates only PAGE / NUMPAGES / DATE / TIME at layout time (bridge/mod.rs:3647-3690). SEQ nesting is projected and TOC result runs are recognised for spacing. There is no insert-field, update-field or TOC-generate API (grep for `fn *field*|*toc*` found only `field_run_digest`).

## 15. Bookmarks / hyperlinks

- Hyperlinks: **provided**. `set_hyperlink(ctx, StoryRange, Option<Any>)` (format.rs:1544) with payload `{"href", "tooltip", anchor/custom keys...}`; `None` clears. The hyperlink attribute is protected from generic formatting.
- Bookmarks: **not present as an API**. ops/bookmarks.rs only carries existing bookmark offsets through edits, Word-style (`pub(crate)`, no public fns). There is no add/remove/rename bookmark.

## 16. Comments: **provided (add, re-anchor, reply/resolve via metadata, delete via raw op)**

- `add_comment(&self, ranges: &[StoryRange], author: &str, date: &str, body: Any) -> EditResult<CommentId>` (lib.rs:1733). Session: `add_comment(ranges_json [{story,startPara,startOffset,endPara,endOffset}], author, date, body_json) -> {"commentId"}`. Multi-range sticky anchors (start Assoc::After, end Assoc::Before).
- `set_comment_ranges(id, ranges)` re-anchors.
- `update_comment_metadata(id, patch)` accepts only `body`, `author`, `date`, `done: bool` (resolve) and `parentId: String|null` (reply threading) (lib.rs:1840-1855). A **reply** is `add_comment` + `update_comment_metadata({"parentId"})`. **Resolve** is `{"done": true}`.
- **Delete**: there is no named method. Use `RawOp::RemoveComment { id }` through `apply_raw_ops` (raw.rs:61).
- Reads: `list_comments() -> Vec<CommentInfo>`, `find_comment_range`, `resolve_comment` (resolved offsets), `comment_text_target_json`. Bodies are opaque `Any`, not editable stories.
- Write-back: DP/serializer/comment_splice.rs, parts.rs (`serialize_comments_part`, `commentsExtended`/`commentsIds`/`commentsExtensible`), comment_references.rs.

## 17. Revisions / track changes: **provided**

- Record mode: pass an `EditCtx::...().suggesting()` per call, `author_name`/`author_date` in the session facade, or `EditStep.suggest = Some(EditSuggestion{author,date})` in batches. Tracked kinds: insertion, deletion (text kept with `del`), pPrIns (split), pPrDel (merge), pPrChange, rPrChange, trIns, trDel, tableIns, tableDel (review.rs:155-161). Compound ops share one revision id.
- Accept/reject: `accept_change(ctx, &ChangeTarget)` / `reject_change` (by revision id anywhere, or every change overlapping a range), `settle_revisions(accept_ids, reject_ids, &UndoSession)` (atomic, outside undo history).
- Reads: `list_revisions() -> Vec<RevisionInfo>`, `list_changes(story)`, `revision_stamps`, `find_change_range`, `revision_ids_at`, `proposal_revision_ranges_json`.
- There is no document-level "track changes on" flag. Record mode is per call.

## 18. Content controls: **provided (list/find/fill/value/repeat)**

`content_controls.rs`: `list_content_controls`, `find_content_controls(ContentControlQuery{Id|Tag|OoxmlId|Alias})`, `list_docx_content_controls(bytes)`, `list_package_content_controls`. Fill a plain/rich text control with batch `SetContentControlText` (locked, bound, nested, non-text and ambiguous controls are refused as data). Session: `set_content_control_value[_at|_index]` (checkbox, dropdown and date values via the embed `value`), `clear_content_control_value`, `repeat_content_control_at` (repeating section), `content_control_targets_json`. There is no API to create or remove a control or edit its properties (tag, alias, lock).

## 19. Find / replace: **find = provided; replace = single-target only**

- `find_text(&FindTextRequest{text, within: SearchScope, view, limit})` returns `FindTextResponse{version, matches: Vec<TextMatch{text, range: TextRange}>, truncated}` (exact, case-sensitive, max 10000). Matches are reusable as `TextTarget::Range`.
- `search_text(query, case_sensitive, limit) -> Vec<TextSearchMatch>` (search.rs:166) covers all stories, body first.
- `find_in_document(.., FindOptions{case_sensitive, limit})` and `resolve_search` (queries.rs:537/586).
- Replace: `ReplaceText` with `TextTarget::Search` (must be one unique match) or a list of `Range` targets from `find_text` in one batch. There is no replace-all helper, regex or whole-word search.

## 20. Clipboard / import / export

- Paste: rich text via `replace_range_rich(ctx, StoryRange, Vec<RichRun{text, attrs}>)` (ops/text.rs:751) and batch `runs`. Tables via `insert_table_fragment` (JSON fragment). There is **no DOCX-fragment, HTML or Markdown import** (grep for `html|markdown|paste|import|clipboard` fns found only exports).
- Copy/export: `structured` (DE/structured/mod.rs) has `EditingDoc::export_structured(&ExportOptions)` / `export_markdown`, `export_docx_structured(bytes, opts)`, `export_docx_markdown`, `export_package_structured`, and `render_docx_markdown(content, &MarkdownOptions)` (structured/markdown.rs:21; tables Markdown cannot express are emitted as HTML). It is **read-only**: anchors, `RevisionView`, diagnostics, and an optional page map through `EngineSession::export_structured_with_pages`. `selection_text_json` gives the plain text of a selection.

## 21. Undo / redo: **provided (yrs UndoManager, CRDT-inverse, not snapshots)**

DE/undo.rs: `UndoSession` (`new`, `with_clock`, `track(&EditingDoc)`, `undo()`, `redo()`, `can_undo/can_redo`, `add_undo_barrier()`, `set_capture_mode(UndoCaptureMode{Auto|Manual})`, `set_input_time`, `select_story`, `changed_stories`) wraps `DocUndoManager` over `yrs::undo::UndoManager`, scoped on the `stories` root so all stories share one history. Only `EditOrigin::Local` transactions are tracked; Agent, Remote and System are not. Grouping: Auto merges transactions within `UNDO_CAPTURE_TIMEOUT_MS = 500` (driven by an injectable clock and host input times), and Manual merges until `add_undo_barrier`. `UNDO_DEPTH = 100` is a target only. Comment anchors and paragraph identities are repaired across undo. Batch `EditHistory::Separate` makes exactly one step, and `None` keeps the batch out of history. Undo is local-only and works under concurrent remote edits (tests/undo_concurrent_removal.rs).

## 22. Save round-trip: **provided in docx-parse/docx; NO native EditingDoc→bytes**

- `betteroffice_docx::Document::save() / save_with_options(SaveOptions{now, update_modified_date, modified_by}) / save_report() -> SaveReport{bytes, kept_unchanged: Option<KeptUnchanged{structure, paragraphs}>, structure_dropped: Option<Vec<DroppedStructure>>, whole_model_write}` (DX/document.rs:559-616; DX/types.rs:69). An unchanged document returns the source bytes unchanged. Otherwise it replays the logged edits in an `EditingDoc` to get a `paragraph_save_plan` and falls back to a whole-model write.
- Writer: `docx_parse::serializer::write_docx_s13(request: S13SaveRequest, original_docx: &[u8]) -> Result<Vec<u8>, ParseError>`, `write_docx_s13_parts_with_report`, `write_docx_s13_with_warnings` (DP/serializer/s13.rs:151). `S13SaveRequest { determinism, document: DocumentBody, header_entries, footer_entries, footnotes, endnotes, footnote/endnote_separators, relationship_entries, numbering, options, selective, paragraph_ids: Option<S13ParagraphIds> }`. The original archive entries seed the output in archive order, and only editor-owned parts are rewritten or appended. Selective saves **splice exact UTF-8 spans of changed paragraphs** ("never parse and re-emit unchanged markup", s13.rs:1-5) through `paragraph_patch/*`, `splice.rs`, `table_splice.rs`, `section_patch.rs` and `comment_splice.rs`. The report carries `kept_unchanged` / `structure_dropped`. Unknown parts (styles, settings, custom XML, ...) are copied through, and unknown inline XML is kept as `rawInlines` marks (`RawOp::SetRawMark`).
- `EditingDoc::paragraph_save_plan() -> ParagraphSavePlan { assignments, patched_parts, spliced_parts, section_spliced_parts, whole_parts, touched_parts }` (identity.rs:320/4315) says which parts can be patched or spliced versus written whole.
- **Gap**: nothing in Rust converts a live `EditingDoc`/`EditSessionCore` (yrs stories) into the `DocumentBody`/header/note model that `S13SaveRequest` needs. The JS package does that, and the crate tests hand-build the request from `story_segments` (tests/edit_batches.rs:1880-1953). `materialize_docx()` re-parses the *source*, not the edits. A Rust host has to write that segments→model mapping itself, or use `betteroffice_docx::Document`, which can only do single-run paragraph text replacement plus `model_mut()`.

## 23. Document compare: **provided (body text only)**

`EditSessionCore::compare_docx_json(original, revised, options_json)` (session/exports.rs:96) takes options `{author, date, granularity?: word|char, unsupported?: fail|report, limits?}`. It opens the original into an empty session and applies the text differences of aligned body paragraphs as tracked rich replacements in one batch outside undo. The host then saves and calls `finish_compared_docx_json(saved_bytes)` (verified against both inputs) or `fail_compared_docx_json(msg)`. Any structural, table, field, object, formatting, paragraph insert/delete/move or existing-revision difference is a blocking diagnostic (`CompareDiagnosticCode`, compare/mod.rs:74). The diff engine is `ooxml_diff::diff_tokens<T: PartialEq>(old, new, DiffLimits) -> Result<TokenDiff, DiffLimitExceeded>` (OD/lib.rs:110), a bounded LCS with `LimitFallback::{Error, ReplaceMiddle}`.

## 24. Summary table

| Area | Status | Main API / file |
|---|---|---|
| Versioned batch edits | provided | `EditingDoc::apply_edits/validate_edits` batch.rs |
| Run formatting (b/i/u/strike/size/font/color/highlight/sup/sub/lang) | provided | `format_range`, `toggle_format`, `FormatText` format.rs |
| Caps/smallCaps/char spacing/hidden/runStyle | partial (untyped `other` attrs) | `InlineFormatDelta.other`, `RawOp::Format` |
| Paragraph align/indent/spacing/tabs/keep | provided | `set_paragraph_attrs`, tab/indent helpers ops/paragraph.rs |
| Paragraph borders/shading | partial (untyped `other`) | `ParaAttrDelta.other` |
| Styles apply | provided | `SetParagraphStyle`, `restyle_paragraphs` |
| Styles create/modify | not present (lang only) | style_languages.rs |
| Lists | partial | `ensure_list_definition` list_definitions.rs |
| Tables | provided (not in batch API) | ops/table.rs |
| Images | provided (inline); anchor partial | `insert_image`, `set_image_geometry` session/controls.rs |
| Shapes/text boxes | not present | opaque embeds |
| Sections/page setup | partial (no columns) | `SetSectionProperties`, sections.rs |
| Headers/footers text | provided; create/link not present | `hf:{rId}` stories |
| Footnotes/endnotes text | provided; insert not present | `fn:`/`en:` stories |
| Fields/TOC | not present | field embeds preserved |
| Hyperlinks | provided | `set_hyperlink` format.rs |
| Bookmarks | not present (preserved only) | ops/bookmarks.rs |
| Comments | provided (delete via RawOp) | lib.rs:1733-1936, session/review.rs |
| Track changes | provided | `EditCtx::suggesting`, ops/resolve.rs, `settle_revisions` |
| Content controls | provided (fill/value/repeat; no create) | content_controls.rs, `SetContentControlText` |
| Find/replace | find provided; replace single-target | target.rs, search.rs |
| Paste rich text / table fragment | provided | `replace_range_rich`, `insert_table_fragment` |
| HTML/Markdown/DOCX-fragment import | not present | (Markdown export only) |
| Undo/redo | provided (yrs UndoManager) | undo.rs |
| Save (minimal splice, report) | provided in docx-parse/docx | `write_docx_s13`, `Document::save_report` |
| EditingDoc→DOCX bytes natively | not present (host-side mapping) | tests hand-roll it |
| Compare | provided (body text only) | `compare_docx_json`, ooxml-diff |

---

# Appendix C: zgx 0.2.1 input, IME, clipboard and drawing


Scope: can a canvas-drawn word processor page view in offlet (zgx 0.2.1, zgx-desktop 0.2.1, zgx-gpu 0.2.1, zgx-text 0.2.1) take text input, IME, clipboard, caret blink, keys, pointer, scroll/zoom, and draw vector content? This was read from source only. Nothing was compiled or run.

Paths below are relative to `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. App paths are relative to `C:\Users\ADMIN\Desktop\nguyenvu\offlet\src`.

## Verdict table

| # | Capability | Status for a custom canvas | Main API |
|---|---|---|---|
| a | Plain text input (after layout and dead keys) | **Supported for custom widgets** | `InputEvent::Text(String)` to the focused node |
| b | IME composition (TSF/IMM32), candidate window position, Telex reconversion | **Built-in editors only** (`text_input`/`text_area`). There is no public text-input-client trait. A custom node cannot report a caret rect or composition range. | `Ui::focused_editor()` -> `EditorHandle` |
| c | Clipboard text / HTML / image | **Supported for custom widgets** through `PlatformService` | `Platform::{clipboard_text, set_clipboard_text, clipboard_html, set_clipboard_rich_text, clipboard_image, set_clipboard_image, set_clipboard_typed_image}` |
| c | Clipboard RTF / arbitrary native formats | **Missing**. Use `clipboard-win` directly; the app already does this for HTML. | n/a |
| d | Caret blink | **Built-in editors only**. A custom widget can read the system timing and blink its own caret with a timer. | `Ui::caret_blink_settings()`, `zgx::timer::sleep`, `Context::tasks()` |
| e | Key events with modifiers, shortcuts, keymaps | **Supported for custom widgets** | `InputEvent::KeyDown{key, modifiers, repeat}`, `EventContext::key_code()`, `View::keymap` + `on_action` |
| f | Pointer down/move/up, capture, double and triple click | **Supported for custom widgets** | `InputEvent::Pointer*`, `EventContext::click_count()`, `capture_pointer()` |
| g | Wheel scroll, Ctrl+wheel zoom, pinch | **Supported for custom widgets** | `InputEvent::Scroll`, `InputEvent::Pinch`, `View::zoomable(Signal<f32>)`, `View::canvas_view` |
| h | Vector drawing: paths, fills, strokes, gradients, clips, images, shadows, text with a named font | **Supported for custom widgets** via `canvas(draw)` | `zgx::canvas::Canvas` |
| h | Glyph runs (positioned glyph IDs) | **Missing**. Text is drawn by string + `FontStyle` and the scene shapes it. | `CanvasText` |
| h | Arbitrary transforms | **Partial**. There is no transform stack on `Canvas`. Paths take `PathBuilder::transform(Affine)`, text takes `text_transformed(text, Affine)`, images take `ImageData::transformed`, and whole elements take style `rotate`/`scale`. | see §h |
| h | Raw GPU drawing | **Supported** (wgpu painter) | `compose::gpu_view(label, &GpuView)`, `zgx_gpu::viewport::Viewport` |

---

## How events reach a custom widget

- Any `View` gets events with `View::on_event(impl FnMut(&mut EventContext))` (`zgx-0.2.1/src/compose.rs:1450`). It becomes focusable with `.focusable(true)` (`compose.rs:1507`) and gets focus from `e.focus()` or `NodeHandle::focus()`.
- `EventContext` (`src/input.rs:406`) has:
  - fields `event`, `target`, `current_target`, `phase` (`Capture`/`Target`/`Bubble`)
  - `prevent_default()`, `stop_propagation()`, `focus()`, `capture_pointer()`, `release_pointer()`
  - `pointer_modifiers() -> Modifiers`, `click_count() -> u8`, `key_code() -> Option<&str>` (DOM `code`), `start_drag`
- The intended pattern is shown by the test `tests/composition_events.rs::custom_component_can_capture_pointer_and_handle_keyboard_without_scene_writes`: a `div().focusable(true).on_event(..)` captures the pointer, takes focus and handles `KeyDown`.
- offlet already uses this pattern:
  - `xlsx/grid.rs:269-391`: `canvas(draw).focusable(true).context_menu(menu).on_event(..)` handles `PointerDown`/`Move`/`Up`, `click_count()==2`, `capture_pointer`, `Scroll` with Ctrl for zoom, `KeyDown` -> `ready_key`, and `InputEvent::Text(text)` -> `begin_edit(Some(text))`.
  - `docx/view.rs:227-268`: the current docx viewer is a read-only canvas with scroll, Ctrl+wheel zoom and arrow/page keys. It draws pre-rasterised page images with `canvas.image(...)`.
  - `ui.rs:509-596`: window-level shortcuts on the root column with `.takes_unfocused_keys().on_event(shortcuts(app))`.

## (a) Text input: supported for custom widgets

- `InputEvent::Text(String)` is documented "Text typed, after the keyboard layout and dead keys" (`src/input.rs:303-304`).
- Host path: `zgx-desktop-0.2.1/src/application.rs:6122-6203` (`key_input`).
  1. `KeyDown` is dispatched to the focused node first.
  2. Then `InputEvent::Text(event.text)` is dispatched if all of these hold: not prevented (or keys pending), `!modifiers.control`, `!modifiers.meta`, `!ime_active`, and no control characters.
  - So a custom editor must not `prevent_default` printable `KeyDown`s, or it loses their `Text`.
  - Possible caveat: AltGr on Windows can arrive as Ctrl+Alt, which would suppress `Text`. Built-in editors share this path. Verify with a real AltGr layout.
- When no zgx editor has focus, the TSF document is disassociated (`tsf.rs:188-199`, `AssociateFocus(hwnd, None)`). IME text processors are then off for the window, and keys arrive as raw `KeyDown` + `Text`.
- Hook-based Vietnamese tools (Unikey/EVKey) inject Backspace keystrokes plus Unicode characters. These should arrive as `KeyDown{Backspace}` + `Text("ư")` and work on a plain canvas if it implements Backspace. This is inferred from the code path and was not tested.

## (b) IME composition: built-in editors only

### The IME target is always a zgx editor

- `zgx-desktop/src/native_ime.rs:45`:
  ```rust
  pub(crate) fn editable_editor(ui: &Ui, native_focused: bool) -> Option<zgx::widgets::EditorHandle> {
      native_focused.then(|| ui.focused_editor()).flatten()
          .filter(|editor| !editor.is_read_only() && !editor.is_secure())
  }
  ```
- `Ui::focused_editor()` (`zgx/src/widgets.rs:6674`) looks the focused node up in `storage.editors: RefCell<NodeMap<EditorHandle>>`. That map is filled only when `text_input`/`text_area` mount (`widgets.rs:7285`, `7355`).
- `EditorHandle` (`widgets.rs:366`) has private fields (`refresh`, `hint`, `scene`, ...). It is `#[derive(Clone)]` but cannot be constructed outside zgx. There is no trait or registry through which an arbitrary widget becomes a text-input client.
- `application.rs:2935 sync_ime_cancellation` computes `target = editor.map(|e| e.node)`. The only other branch is Linux webkitgtk pages.
  - On Windows with TSF: `tsf.focus(editor)`.
  - Otherwise (IMM32): `window.set_ime_allowed(target.is_some())`.
- Candidate placement: `application.rs:3862 sync_ime_area` calls `editor.input_method_area()`, then `window.set_ime_cursor_area` and `tsf.layout_changed()`. Nothing else feeds it.
- `EditorHandle` geometry the IME reads:
  - `input_method_area() -> Rect` (`widgets.rs:1503`): the converting clause, else the caret node's transformed bounds
  - `composition_area() -> Option<Rect>` (`widgets.rs:1481`)
  - `text_area(range) -> Option<Rect>` (`widgets.rs:1519`), used for TSF `GetTextExt`

### The TSF path (Windows default) bypasses node event listeners

- `zgx-desktop/src/tsf.rs`: one `ITfThreadMgr` + `ITfDocumentMgr` + context per window, over a `TextStore` (`text_store.rs`) that holds `Option<EditorHandle>`.
- It is the default (`tsf::ENABLED = true`). `Application::text_services(false)` (`application.rs:1103`) or `ZGX_TSF=0` switches to winit's IMM32 path.
- `TextStore` (`text_store.rs`) implements `ITextStoreACP2` in UTF-16 over the editor's committed text, with the preedit spliced in. It drives the editor directly, not through `InputEvent`s:
  - `replace()` -> `EditorHandle::insert_text` / `replace_text(range, text)`. This covers a TIP replacing already-committed characters, such as Telex-style corrections or emoji panel input.
  - `start_composition()` over committed text is reconversion. It selects that text and calls `set_composition`.
  - `mark_clauses()` -> `set_composition(text, cursor, clauses)`.
  - `end_composition()` -> `commit_composition` / `cancel_composition`.
  - `area()` -> `EditorHandle::text_area` (GetTextExt).
  - `changes()` reports app-made edits back to the TIP (`OnTextChange`/`OnSelectionChange`).
- Consequence: under TSF, an `on_event` listener on a `text_area` never sees `ImePreedit`/`ImeCommit`. It sees only the effect: the bound `Signal<String>` changes on commit, and `on_caret` fires.
- The IMM32 path does dispatch events: `native_ime::dispatch` (`native_ime.rs:215`) converts winit `Ime::Preedit`/`Commit` into `InputEvent::ImePreedit{text, cursor}` / `ImeCommit(String)` (`input.rs:307-315`), but only when `session_target` is the focused editable editor. Even then the events go to the editor node; there is no route to an arbitrary node.
- While composing on IMM32, `key_input` drops `KeyDown` and `Text` (`!self.ime_active`).

### Vietnamese Telex

- Windows' built-in Vietnamese Telex keyboard is a TSF text service. It composes the current syllable as a composition and may read or replace surrounding committed text through the store. Inside a zgx `text_area`, all of this is handled by `TextStore::replace` / reconversion.
- On a custom canvas there is no TSF document (`AssociateFocus(hwnd, None)`), so the TIP has nothing to compose into. Raw letters probably arrive instead ("aa" stays "aa"); that was not tested.

### Chinese pinyin and other CJK IMEs

- Inside a zgx editor: supported, with clause underline and the candidate window under the converting clause (`ime_clauses.rs` test).
- On a custom canvas: no composition and no candidate window position.

### Workaround options

1. **Hidden or over-the-spot zgx `text_area` as the IME proxy.** Recommended; no fork needed. offlet already does a version of this for the xlsx cell editor (`xlsx/grid.rs:396-442`): an absolutely positioned `text_area("Cell editor", app.input)` with `.reactive_style(place)`, `.on_caret(..)` and `.on_event(editor_keys(..))`, plus `NodeHandle::{selection, set_selection, focus}` in `xlsx/entry.rs`.
   - Mechanics:
     - Place a `text_area(label, Signal<String>)` absolutely at the canvas caret's window position. Use the same font size × zoom (`.text_size`, `.font_family`) so `input_method_area()` (its caret node) lands where the canvas caret is.
     - Make it invisible except while composing: `.text_color(transparent)`, and `EditorHandle::set_caret_style(Some(transparent), Some(0.))` (`widgets.rs:2042`). Get the handle from `NodeHandle::editor()` (`compose.rs:10238`).
     - Alternatively let it show only the preedit "over the spot", the way the xlsx cell editor shows its text.
     - Focus it with `NodeHandle::focus()` when the page is in edit mode.
     - Mirror the current paragraph's text (or a window of text around the caret) into its value, and the selection with `set_selection`. TSF Telex and reconversion read and replace that surrounding text.
     - On value change, diff (common prefix and suffix) and apply the edit to the document model.
     - Read the composition for drawing from `handle.editor.borrow().preedit()` (`text_edit.rs:135 Preedit{text, cursor}`) and `preedit_clauses()` (`text_edit.rs:2240`).
     - Intercept `KeyDown` in its `on_event`, Capture/Target phase, with `prevent_default()` for Enter, Up/Down across lines and pages, paragraph-boundary Backspace/Delete, Ctrl+B/I/U, Ctrl+Z/Y (so the hidden editor's own undo stays out), and Ctrl+C/X/V. That last one matters because zgx's built-in `clipboard_command` acts on any focused editor (`application.rs:4037`).
   - Costs:
     - Two-way text and selection sync between the model and the proxy, with feedback-loop guards. An app edit to the proxy's value cancels an open composition (`TextStore::drop_cancelled`), so do not rewrite it mid-composition.
     - No signal fires on preedit change under TSF, because `EditorHandle::set_composition` only calls `refresh()`. Either redraw the composition with a `cx.frames()` (`FrameClock::next`, `src/frame.rs`) poll while the proxy has focus, or let the proxy render the preedit itself (over-the-spot).
     - The candidate window is only as accurate as the proxy's placement and font match. Mixed fonts and sizes in a run give an approximate rect.
     - Accessibility then reads the proxy's text, not the page.
2. **Fork zgx-desktop (and maybe zgx) with `[patch.crates-io]`, adding a text-input-client trait.**
   - Replace `Option<EditorHandle>` in `TextStore` (`text_store.rs`, about 450 lines of logic) and `Tsf::focus` (`tsf.rs:169`, 1443 lines total) with a trait: UTF-16 len, text, selection, set_selection, replace, set_composition, commit, cancel, area(range), input_method_area, is_composing, cancel revision.
   - Change `native_ime::editable_editor`, `sync_ime_cancellation` and `sync_ime_area` (`application.rs:2935`, `3862`) to consult a node -> client registry, such as a new `Ui` service or `View` method in zgx core.
   - Gives exact caret and clause rects and real Telex reconversion against the true document.
   - Costs: two forked crates to rebase on every zgx release; the IMM32 fallback (`set_ime_allowed`/`set_ime_cursor_area`) must also be wired; macOS and Linux paths would need the same change.
3. **Own TSF implementation in offlet** (windows crate COM: `ITextStoreACP2` + composition sink + display attributes, about 1.5k lines of unsafe code).
   - It would fight zgx over `ITfThreadMgr::AssociateFocus` on the same HWND. zgx calls `AssociateFocus(hwnd, None)` whenever its editor focus turns off (`tsf.rs:188-199`), and offlet has other zgx text fields (find, formula bar, sheet rename) that create zgx's `Tsf`.
   - Also needs the HWND. Not recommended.
4. `Application::text_services(false)` (IMM32) does not help on its own: `set_ime_allowed(true)` is still only called for a zgx editor target.

## (c) Clipboard: supported for custom widgets, except RTF

- Get the service in a component with `cx.try_service::<zgx::platform::PlatformService>()`. offlet does this at `ui.rs:597` and stores it in `app.nodes.platform`. `PlatformService(pub Rc<dyn Platform>)` is at `zgx/src/platform.rs:373`.
- `trait Platform` (`zgx/src/platform.rs:112`), implemented by `zgx-desktop/src/platform.rs:44 impl Platform for Desktop`:
  - `clipboard_text() -> Option<String>`, `set_clipboard_text(String) -> bool`
  - `clipboard_html() -> Option<String>` (`#[doc(hidden)]`; reads Windows "HTML Format"). Desktop impl at `platform.rs:184`.
  - `set_clipboard_rich_text(text, html) -> bool`. offlet uses it in `xlsx/clipboard.rs:163`.
  - `set_clipboard_typed(text, html, &[(mime, text)])`, `clipboard_types()`, `clipboard_typed(mime)` (`#[doc(hidden)]`). These are app MIME types written as Chromium web custom data, not native Windows formats.
  - `clipboard_image() -> Pending<Option<ImageData>>` (async; Windows PNG, else DIB), `set_clipboard_image(Arc<ImageData>) -> Pending<bool>` (PNG + DIB)
  - `set_clipboard_typed_image(text, html, types, png: Arc<[u8]>) -> Pending<bool>`: text, HTML and image in one clipboard change
  - `clipboard_files()`
- RTF is missing: there are no RTF hits anywhere in `zgx-desktop/src`. Use `clipboard-win` directly. offlet already reads "HTML Format" this way (`xlsx/html.rs:33`, `clipboard_win::raw::register_format("HTML Format")`), so the same approach works for "Rich Text Format".
  - Writing RTF together with zgx's text and HTML in one clipboard change is not possible through zgx. Write all formats yourself with `clipboard-win`, or accept that a separate write replaces zgx's.
- Keys: Ctrl+C/X/V, Ctrl+Insert, Shift+Insert and Shift+Delete reach the focused custom node as `KeyDown`. zgx's own `clipboard_key`/`clipboard_command` (`application.rs:4012-4034`, alias table at `application.rs:7405`) acts only for `focused_editor()` or selectable display text. The canvas must therefore handle all six chords itself.
- Related built-in editor hooks: `View::on_paste`, `on_copy`, `on_selection_copy` (`compose.rs:1199-1231`).

## (d) Caret blink: built-in editors only

- `src/caret_blink.rs`: "The focused editor's caret blinking". `Blink` tracks one caret `NodeId`, set by editors through `pub(crate) restart/release`.
- Public API:
  - `Ui::set_caret_blink(Option<CaretBlink>)`, `Ui::caret_blink_settings() -> Option<CaretBlink>`, `Ui::caret_blinked_off()`
  - `CaretBlink{on, off, timeout}` (`caret_blink.rs:36`). The desktop host fills it from `GetCaretBlinkTime`.
  - `#[doc(hidden)] set_native_caret` / `native_caret`
- Custom caret recipe:
  1. Read `caret_blink_settings()` for the system's on/off/timeout.
  2. Spawn a loop with `cx.tasks().spawn(async move { loop { zgx::timer::sleep(on).await; visible.set(false); ... } })` (`compose.rs` `Context::tasks()`, `src/timer.rs:205 sleep`).
  3. Reset it on every edit or caret move, and stop it on `InputEvent::Blur` or after the timeout.
  4. To avoid repainting the whole page each phase, draw the caret as a separate small `div()` overlay (absolute, `bg`), the way `reference_marks`/`guide_line` overlay the grid, not inside the page canvas.

## (e) Keys and shortcuts: supported

- `InputEvent::KeyDown{key: Key, modifiers: Modifiers, repeat: bool}` and `KeyUp{key, modifiers}` (`input.rs:288-302`).
- `Modifiers{shift, control, alt, meta}` with `primary_shortcut()` (`input.rs:15-29`). `Key` covers `Character(String)`, arrows, `Function(n)`, and the rest (`input.rs:79`).
- `EventContext::key_code()` gives the physical code (`"KeyB"`), which is layout-independent and useful with Vietnamese and other layouts.
- Declarative bindings (`src/actions.rs`):
  - `Keymap::new().bind(KeyBinding::new(..))` / `KeyBinding::code(code, modifiers, action)` with `.when(context)`, attached by `View::keymap(Keymap)` (`compose.rs:1455`)
  - handled by `View::on_action::<T>(|&T, &mut EventContext|)` (`compose.rs:1461`)
  - multi-chord sequences are supported, with replay of unmatched keys
- offlet today matches keys manually in `on_event` (`xlsx/keys.rs::ready_key`, `xlsx/entry.rs::entry_key`, `ui.rs::shortcuts`).
- Window zoom keys (Ctrl +/-/0) are zgx's unless the app takes them or calls `Ui::set_zoomable(false)` (`src/zoom.rs`).

## (f) Pointer: supported

- Events: `PointerDown{x, y, button}`, `PointerUp`, `PointerMove{x, y}`, `PointerEnter`, `PointerLeave`, `PointerCancel` (`input.rs:212-258`). Coordinates are window points; convert with `NodeHandle::window_bounds()` as `xlsx/grid.rs:386` does.
- `EventContext::click_count() -> u8`: "1, 2 for a double click's second, 3 for a triple's and on past it" (`input.rs:512-515`). `Ui::set_double_click_time` is at `input.rs:1173`.
- Drag selection: `capture_pointer()` / `release_pointer()`; `PointerMotion` with `lock_pointer`.
- Other: `View::context_menu(|&ContextMenuEvent| Vec<..>)`, which offlet uses; drag-and-drop with `start_drag`, `InputEvent::Drag`, `FilesDrop`.
- Editors have built-in drag-scroll near the edges. A canvas must implement its own auto-scroll during a drag.

## (g) Scroll and zoom: supported

- `InputEvent::Scroll{x, y, delta_x, delta_y}` (in points) and `InputEvent::Pinch{x, y, delta}` (`input.rs:261-281`). offlet handles Ctrl+wheel itself (`xlsx/grid.rs:342`, `docx/view.rs:231`).
- `View::zoomable(Signal<f32>)` (`src/zoom.rs:340`): Ctrl+wheel and pinch over the element drive a zoom signal (25% to 500%) and stop the window from zooming there.
- `View::canvas_view(|| CanvasView{x, y, scale})` (`compose.rs:2335`, `src/scene_view.rs:13`): pans and zooms the drawn canvas without calling `draw` again. Pair it with `Canvas::raster_text()` so text scales with the raster during a gesture, then redraw crisp text at rest.
- `scroll(offset: Signal<f32>)` view (`compose.rs:3535`) is a native scroll container, if pages are laid out as children rather than as one big canvas.

## (h) Drawing: supported via `canvas`; no glyph-run API

- Constructor: `compose::canvas(draw: impl FnMut((f32, f32)) -> Canvas + 'static) -> View` (`compose.rs:2450`).
  - `draw` is reactive: the signals it reads re-run it. Equal `Canvas` values keep their pixels and uploads (`canvas.rs:878`).
- `zgx::canvas::Canvas` (`src/canvas.rs:880`):
  - `fill(Path, impl Into<Brush>)`, `fill_rule(Path, Brush, FillRule)`, `stroke(Path, Brush, Stroke{width, cap, join, miter_limit, dash, dash_offset})`
  - `clip(Path, FillRule)` ... `restore()`: nested clips with any path
  - `image(Arc<ImageData>, Rect, ObjectFit, radius, opacity)`
  - `shadow(Path, Color, offset, blur, spread)`
  - `text(CanvasText)`, `text_transformed(CanvasText, Affine)`
  - `extend(&Canvas)`, `raster_text()`
- `Path` (`canvas.rs:69`):
  - shortcuts `rectangle`, `rounded_rect`, `ellipse`, `line`
  - `Path::builder()` with `move_to`, `line_to`, `quadratic_to`, `cubic_to(Point, Point, Point)`, `arc`, `close`, `append`, `transform(Affine)` and `build() -> Result<Path, _>`
- `Brush` (`canvas.rs:377`): `Solid`, `Linear`, `Radial`, `Conic` (with `Affine` placement) and `Slash`. There is no image or pattern brush.
- Text: `CanvasText{text: Arc<str>, x, y, size, color, font: FontStyle, anchor, baseline, width, known_size}` (`canvas.rs:645`). It is shaped by the scene: one string per run at a position.
  - `FontStyle` (`src/text_layout.rs:475`): `family: FontFamily::{SansSerif, Serif, Monospace, Named(Arc<str>)}`, `weight: u16`, `italic`, `line_height`, `letter_spacing`, `features: FontFeatures` (OpenType tags), `align`, `fallbacks: Arc<[FontFamily]>`, `underline`.
  - There is no strike or decoration field in `FontStyle`. Draw strike-through as a path; offlet's `xlsx/paint.rs` `Look` already does this.
  - Bundled fonts: `Application::font(FontData)` (`zgx-desktop/src/application.rs:1028`), `WindowFactory::add_font` / `replace_font` (`application.rs:613`, `633`), `zgx_gpu::text::FontData::new(bytes)` (`zgx-text/src/text.rs:128`). Docx embedded or substituted fonts can be registered at runtime this way.
  - Measuring: `zgx::canvas::measure_text_in(text, size, width, &FontStyle) -> Option<(f32, f32)>` works only inside a canvas `draw` (`canvas.rs:801`). offlet caches it in `xlsx/paint.rs:45 measure`.
  - There is no public hit-test or caret API for canvas text. A custom editor must compute caret x and hit-test itself by measuring prefixes or cluster widths per run. Use `zgx::text_layout::grapheme_ranges` (`text_layout.rs:1519`) and `break_opportunities` (`text_layout.rs:2310`) for boundaries.
  - `Scene::shape_text_with_font(text, size, width, &FontStyle) -> Box<dyn TextLayout>` (`scene.rs:8079`) returns a `TextLayout` with `hit_test`, `caret`, `selection`, `carets_x` (`text_layout.rs:698`). It is reachable through `NodeHandle::scene()`. This is a public but low-level route to real shaping geometry and is worth evaluating for line layout and hit testing.
  - Glyph runs (glyph IDs + advances) are **missing**. `zgx-gpu` has only internal `plain_glyph_places`/`rich_glyph_places`/`glyph_image` (`zgx-gpu/src/lib.rs:21564-21674`), not a drawing API. An exact Word-compatible layout from the `betteroffice-docx` engine cannot be drawn glyph by glyph; draw positioned run strings instead, or rasterise.
  - Text and shape z-order is interleaved in at most `MAX_LAYERS = 8` layers (`canvas.rs:844`). Past that, the remaining texts go over everything drawn after them. This matters for pages that interleave many highlights, images and text. `raster_text()` avoids the limit by drawing text into the raster.
- Transforms: there is no push/pop transform on `Canvas`.
  - Paths: `PathBuilder::transform(Affine)`.
  - Text: `text_transformed(text, Affine)`. offlet uses it in `pptx/paint.rs:270`.
  - Images: `ImageData::transformed(Affine)` (`src/image.rs:426`). Whether `Draw::Image` honours that transform inside a canvas was not verified.
  - Elements: style `.rotate()`, `.scale()` and `.transform_origin()` (`src/style.rs:3438-3509`, test `tests/composition_local_transform.rs`). `zgx::affine::Affine` provides `translation`, `scale`, `rotation`, `then`, `inverse` and `point`.
- GPU route: `compose::gpu_view(label, &GpuView)` (`compose.rs:3510`) with `zgx_gpu::viewport::view(painter: impl Viewport)` (`zgx-gpu/src/viewport.rs:112`) gives full wgpu control, composited as an image. Text rendering would then be entirely yours; overkill for pages.
- Tests showing intended canvas use: `tests/canvas.rs`, `tests/affine_images.rs`, and in `zgx-gpu`: `tests/canvas.rs`, `tests/canvas_picture.rs`, `tests/transforms.rs`.

## Tests that show intended usage

- `zgx/tests/composition_events.rs`: custom focusable component with pointer capture and keys (`:135`); a parent capture-phase listener cancels editor text (`:117`); an editor target hook intercepts text and deletion (`:206`).
- `zgx/tests/composition_editors.rs:47-56,585-595`: `ImePreedit`/`ImeCommit` dispatched to a focused `text_input`/`text_area`. The preedit does not touch the bound value; commit writes it.
- `zgx/tests/ime_clauses.rs`: clause underline, and `composition_area` as the candidate rect.
- `zgx/tests/editor_caret_blink.rs`, `editor_native_caret.rs`: blink is the focused editor's only.
- `zgx-desktop/src/native_ime.rs` unit tests (`:274-712`): an IME session is tied to the focused editable editor; read-only and password fields reject it.
- `zgx-desktop/src/text_store.rs` unit tests (`:567-942`): TSF store behaviour, including reconversion (`a_composition_over_committed_text_reconverts_it`), app edits cancelling a composition, and `GetTextExt` area.
- No test dispatches IME to a non-editor node, and no code path does.

## Summary for the spec

- A canvas-drawn page view gets keys, raw text, pointer (including double and triple click), wheel, pinch, clipboard (text, HTML, image) and full vector drawing from zgx today, as offlet's xlsx grid already does.
- It does **not** get IME composition or candidate-window placement. Those are tied to zgx's own `EditorHandle`.
- Cheapest viable path: an over-the-spot or hidden `text_area` proxy positioned at the caret, mirroring the current paragraph (pattern already in `xlsx/grid.rs::editor`).
- Proper path: fork zgx-desktop's `tsf.rs`/`text_store.rs` behind a client trait.
- RTF needs `clipboard-win`. Caret blink needs a custom timer overlay. Exact glyph-run drawing is not available; text is drawn as shaped strings per run.
