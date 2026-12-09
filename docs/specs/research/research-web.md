# Markdown viewing/editing for a native Rust app: web research

Researched 2026-12-09. Sources: primary docs, upstream repos and issues, crates.io API, and crate tarballs downloaded from static.crates.io and unpacked under `%TEMP%/offlet-spec/raw/` (the local cargo registry held none of these crates, only bitflags, memchr and getopts). Nothing was compiled.
"Unverified" means no primary source was found.

---

## PART A: How the main Markdown editors work

### Comparison table

| Editor | Source of truth | How editing works | Round-trip on open+save | Key sources |
|---|---|---|---|---|
| Obsidian | Raw text (the CM6 document *is* the .md text) | Live Preview = CodeMirror 6 editor + decorations that hide/replace/style syntax over the raw text; Source mode = same editor without the hiding; Reading view = separate Markdown->HTML render (extended by "post processors") | Lossless: bytes unchanged except what the user types (follows from raw-text model) | docs.obsidian.md Editor extensions, Decorations, Markdown post processing; obsidian-hub Live Preview guide |
| Zettlr | Raw text (CM6) | CM6 ViewPlugins per construct (`render-emphasis.ts`, `render-images.ts`, `render-math.ts`, `render-tasks.ts` ...) using `Decoration.replace` + `WidgetType`; GPL-3.0 | Lossless (raw-text model) | Zettlr repo `source/common/modules/markdown-editor/renderers/` |
| Typora (closed source) | Internal document model (DOM/AST); file regenerated on save | WYSIWYG "hybrid" contenteditable; Source Code mode for raw | Mostly preserves, not guaranteed. Dev (2017): existing files are parsed "loose" and saved "in its original styles/specs". History of normalizing: tables auto-prettified and ordered lists renumbered until ~2018 (#1189/#1188), code blocks copied as ``` (#1769); export/reformat goes via AST+pandoc and turns reference links inline | typora-issues #369, #1316, #1189, #1769; support.typora.io/Markdown-Export |
| MarkText (muya) | Block tree ("state"); file rebuilt on save | contenteditable blocks; `markdownToState` (marked lexer) -> edit -> `stateToMarkdown` | Lossy/normalizing by design: maintainer issue #2189 "Document is modified when opened", open since 2020; inserts blank lines after headings/lists/code (#5043); rewrote ordered-list numbers (#4776); tight lists became loose (#5861); fixes landing through Oct-Dec 2026 | marktext #2189, #5043, #4776, #5854/#5861 |
| Notion | Block database (not a file) | Blocks + Markdown *input shortcuts* (`**`, `#`+space, `[]`) | Import/export is lossy: callouts exported as HTML, databases become CSV, views/forms not exported, re-uploading an export does not rebuild the workspace | notion.com/help/export-your-content, writing-and-editing-basics, developers.notion.com |
| ProseMirror + prosemirror-markdown | ProseMirror doc tree (schema) | markdown-it tokens -> PM tree; `MarkdownSerializer` writes text | Normalizes: bullets default `*`, em `*`, strong `**`, soft line breaks parsed to a space (hard wraps lost), links always written inline `[t](href)` or `<url>` (reference definitions lost), code fences ``` , lists loose by default (`tightLists: false`), no inline HTML in default parser | prosemirror-markdown README, `src/to_markdown.ts`, `src/from_markdown.ts` |
| Milkdown | ProseMirror tree; parse/serialize via remark (mdast) | ProseMirror editor; remark-parse in, remark-stringify out | Normalizes: before Dec 2026 `- a` -> `* a`, tables padded, setext -> ATX, reference links -> inline. PR #2557 (merged 2026-12-01) adds opt-in `preserveSourceCtx` (byte-for-byte while unedited); PR #2560 (merged 2026-12-01) preserves list marker. Which release ships them: unverified | Milkdown PRs #2557, #2560; remark-stringify defaults |
| Tiptap (`Markdown` extension, Beta) | ProseMirror/Tiptap JSON | MarkedJS lexer -> per-extension parse handlers; per-extension render handlers -> Markdown | Not documented as lossless; docs warn "edge cases", comments lost, a table cell holds only one child node. Normalization details unverified | tiptap.dev/docs/editor/markdown |

### Notes and evidence

**Obsidian**
- "Obsidian uses CodeMirror 6 (CM6) to power the Markdown editor." "If you want to change how the document looks and feels in Live Preview, you need to build an editor extension." For the Reading view the docs point to a Markdown post processor instead. https://docs.obsidian.md/Plugins/Editor/Editor+extensions
- Decorations doc: "Mark decorations style existing elements. Widget decorations insert elements in the document. Replace decorations hide or replace part of the document with another element. Line decorations add styling to the lines". Use a state field "if you want to make changes that could change the content of the viewport, for example by adding line breaks". https://docs.obsidian.md/Plugins/Editor/Decorations
- Reading view: "the post processor runs after the Markdown has been processed into HTML." https://docs.obsidian.md/Plugins/Editor/Markdown+post+processing. Which engine Obsidian uses for Reading view is not documented (closed source): unverified.
- Community guide from the 0.13 era, quoting the devs: Live Preview "should be very similar, DOM wise, to Desktop CM6: Editor (Source) with the exception that inactive markdown tokens are replaced with a zero width space". https://github.com/obsidian-community/obsidian-hub/blob/main/04%20-%20Guides%2C%20Workflows%2C%20%26%20Courses/Guides/How%20to%20update%20your%20plugins%20and%20CSS%20for%20live%20preview.md
- Forum: the syntax elements are added and removed from the DOM as the cursor moves, so they are not hidden with CSS. https://forum.obsidian.md/t/markdown-formatting-characters-in-live-preview/50439
- No first-party statement says "saving never reformats". That follows from the raw-text CM6 model, so it is inference.

**CodeMirror 6 primitives** (https://codemirror.net/docs/ref/#view.Decoration)
- `Decoration.mark`: "influences the styling of the content in its range".
- `Decoration.widget`: "displays a DOM element at the given position". `block: true` draws it between lines.
- `Decoration.replace`: "replaces the given range with a widget, or simply hides it". `block` makes it block-level, default false. `inclusive` defaults to false for inline and true for block replacements.
- `Decoration.line`: adds DOM attributes to a line.
- `WidgetType`: `toDOM`, `eq` (avoids redraw when equal; the default always redraws), `ignoreEvent` (by default the editor ignores all events in the widget).
- `EditorView.atomicRanges`: "ranges that should be treated as atoms as far as cursor motion is concerned". Programmatic selection can still land inside.
- `EditorView.decorations`: "Only decoration sets provided directly are allowed to influence the editor's vertical layout structure". Decorations supplied as functions "must not introduce block widgets or replacing decorations that cover line breaks". So block replaces (rendered tables, images, math blocks) must come from a StateField.

**Zettlr**: the renderer folder lists base-renderer, render-admonitions, -blockquotes, -citations, -emphasis, -headings, -hr, -iframes, -images, -links, -math, -mermaid, -pandoc-div-span, -persistent-marks, -tasks. `render-emphasis.ts` uses `ViewPlugin`, `Decoration.replace({})` to hide marks and `Decoration.replace({ widget: new BulletWidget(...) })`. https://github.com/Zettlr/Zettlr/tree/develop/source/common/modules/markdown-editor/renderers , https://github.com/Zettlr/Zettlr/blob/develop/source/common/modules/markdown-editor/renderers/render-emphasis.ts . Licence GPL-3.0 (GitHub API): don't copy code.

**Typora**
- Dev abnerlee, 2017-05-22: if a user edits an existing file, "Typora will use "loose" rules to parse and save changes in its original styles/specs". https://github.com/typora/typora-issues/issues/369
- 2018: "Typora recently changed to no longer automatically prettify tables (#1189) or renumber ordered list items (#1188)". https://github.com/typora/typora-issues/issues/1316 , https://github.com/typora/typora-issues/issues/1189
- Copying converts code blocks to ``` even when the source used ~~~ or indentation. https://github.com/typora/typora-issues/issues/1769
- Official: "Typora does not have built-in markdown convert, reformat or lint function". The export route goes through "an internal data model (AST)" and pandoc, and is "not done line by line" (example: a reference link becomes inline). https://support.typora.io/Markdown-Export/
- Its internals are closed, so what it does today on open+save without edits is unverified beyond the issues above.

**MarkText / muya**
- #2189, opened by maintainer fxha 2020-06-06 and still open: "we don't store the document as string ... but as block structure with minimal information", "we need to build the text file when saving", "we don't know the formatting of the original document and apply the default style". https://github.com/marktext/marktext/issues/2189
- #5043 (2026-07-30, closed as a duplicate of #2189): normalizes on open, "injecting mandatory blank lines after headers, lists, and code blocks", which leaves a false unsaved state and noisy Git diffs. https://github.com/marktext/marktext/issues/5043
- PR #4776 preserves ordered-list source markers. https://github.com/marktext/marktext/pull/4776
- PR #5854 / issue #5861: a tight list reopened as a loose list after saving. https://github.com/marktext/marktext/pull/5854
- Pipeline files: `packages/muya/src/state/markdownToState.ts`, `stateToMarkdown.ts`, `utils/marked/*` (from the GitHub tree API).

**Notion**
- "A page's content is represented by a list of block objects"; "Nearly everything users see inside Notion is represented as blocks." https://developers.notion.com/docs/working-with-page-content
- "Notion supports many Markdown shortcuts" (`**`, `*`, `~`, `#`+space, `[]`). https://www.notion.com/help/writing-and-editing-basics
- Export: "Callout blocks will be exported as HTML, as there is no Markdown equivalent"; databases become CSV; Form views can't be exported; "You can't instantly recreate your workspace by reuploading your exported workspace content." https://www.notion.com/help/export-your-content

**prosemirror-markdown**: README https://github.com/ProseMirror/prosemirror-markdown. The repo was archived 2026-04-01 and moved to code.haverbeke.berlin.
- Base schema: paragraph, blockquote, hr, heading, code_block, ordered/bullet_list, list_item, image, hard_break, plus marks em, strong, link, code. It has no tables, no HTML and no reference definitions.
- Serializer, `src/to_markdown.ts`: `bullet_list` writes `node.attrs.bullet || "*"`, em `{open:"*"}`, strong `{open:"**"}`, links always `[..](href "title")` or `<url>`, hr `node.attrs.markup || "---"`, `tightLists` defaults to false. https://github.com/ProseMirror/prosemirror-markdown/blob/master/src/to_markdown.ts
- Parser, `src/from_markdown.ts` line 149: `handlers.softbreak = ... state.addText(" ")`. Hard-wrapped paragraphs therefore come back unwrapped. https://github.com/ProseMirror/prosemirror-markdown/blob/master/src/from_markdown.ts

**Milkdown / remark**
- PR #2557: "`- a` becomes `* a` ... a table gets padded, a setext heading becomes an ATX heading, a reference link becomes an inline link". The new `preserveSourceCtx` "is off by default". https://github.com/Milkdown/milkdown/pull/2557
- PR #2560: "The serializer wrote every bullet list with `*` and every ordered list with `.`, whatever the markdown had." https://github.com/Milkdown/milkdown/pull/2560
- remark-stringify defaults: bullet `*`, emphasis `*`, strong `*`, fence `` ` ``, fences true, rule `*`, setext false, listItemIndent `one`, incrementListMarker true. https://github.com/remarkjs/remark/tree/main/packages/remark-stringify

**Tiptap**: "This extension integrates MarkedJS as its parser". It is tagged Beta, "may have edge cases". Comments may be lost; tables allow "only one child node per cell". https://tiptap.dev/docs/editor/markdown

**Takeaway for a native app**: there are two families.
1. Raw-text editors (Obsidian, Zettlr): a text buffer plus a parser that gives source ranges, with decorations that hide or replace ranges. They are lossless by construction and the parser only needs offsets, not a serializer.
2. Tree editors (Typora, MarkText, ProseMirror/Milkdown/Tiptap): they need a serializer and they normalize. Every tree-based one has a documented record of reformatting files, and the fixes are recent and opt-in (Milkdown, Dec 2026) or still in progress (MarkText).

---

## PART B: Rust parsers and highlighters

### B1. Markdown parsers

Versions from the crates.io API on 2026-12-09. Features were checked in the unpacked crate source.

| | pulldown-cmark 0.13.6 | comrak 1.4.0 | markdown (markdown-rs) 1.0.0 |
|---|---|---|---|
| Model | Pull parser, event iterator (no AST) | AST (arena: `typed-arena`) + HTML/CommonMark/XML renderers | Event state machine -> HTML, or `to_mdast` (mdast tree) |
| GFM tables | `ENABLE_TABLES` | `extension.table` | `gfm_table` (Options::gfm()) |
| Task lists | `ENABLE_TASKLISTS` | `tasklist` (+ `relaxed_tasklist_matching`, `tasklist_in_table`) | yes (GFM task list item) |
| Strikethrough | `ENABLE_STRIKETHROUGH` | `strikethrough` | yes |
| Footnotes | `ENABLE_FOOTNOTES` (GFM style) / `ENABLE_OLD_FOOTNOTES` | `footnotes`, `inline_footnotes` | yes (GFM footnote) |
| GFM extended autolinks (www./bare URL) | **No**: no option flag exists in 0.13.6 `Options` (only CommonMark `<...>` autolinks). Downstream projects post-process Text events | `autolink` (+ `relaxed_autolinks`) | yes ("autolink literal") |
| Raw HTML | Always emitted as `Html`/`InlineHtml` events, and the bundled HTML writer passes them through. No safe mode, so sanitize yourself | Scrubbed by default; `render.unsafe` allows it. Tagfilter removed in 0.56 | Escaped by default ("100% safe HTML by default"); `allow_dangerous_html` / `allow_dangerous_protocol` |
| Math | `ENABLE_MATH` -> `InlineMath`/`DisplayMath` | `math_dollars`, `math_dollars_block`, `math_latex`, `math_code` | yes (`math` extension) |
| Front matter | `ENABLE_YAML_STYLE_METADATA_BLOCKS`, `ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS` | `front_matter_delimiter: Option<String>` | yes (`frontmatter`) |
| Wikilinks | `ENABLE_WIKILINKS` ("Obsidian-style") | `wikilinks_title_after_pipe` / `_before_pipe`, `wikilinks_ignore_embeds` | **No** (not in its extension list) |
| Other | smart punct, heading attrs, definition lists, super/subscript, GFM alerts (`ENABLE_GFM`) | alerts, Obsidian callouts/comments/block ids, description lists, underline, spoiler, highlight, shortcodes (emoji, optional), CJK-friendly emphasis, grid tables | MDX (ESM/expressions/JSX) |
| Source positions | `into_offset_iter()` gives `(Event, Range<usize>)` byte ranges | `sourcepos: Sourcepos{start,end: LineColumn}`, 1-based line/col, col in UTF-8 bytes unless `sourcepos_chars` | mdast `position` with `Point{line, column, offset}`; offset is 0-based |
| Markdown writer | none built in (separate crate `pulldown-cmark-to-cmark`) | `format_commonmark` (CommonMark output with options; it re-renders, so normalizes) | none in crate |
| Spec compliance | "goal is 100% compliance with the CommonMark spec" | Badges: CommonMark 652/652, GFM 670/670; "Compliant with CommonMark 0.31.2" | "100% to CommonMark", "100% GFM, 100% MDX, frontmatter, math"; 2300+ tests, 100% coverage |
| Licence | MIT | BSD-2-Clause | MIT |
| Runtime deps | default: bitflags, memchr, unicase, getopts (CLI), pulldown-cmark-escape (html). With `default-features=false`: **3** (bitflags, memchr, unicase), all with zero further required deps | default features = `cli`, `syntect-onig`, `bon`, which pull clap, syntect+Oniguruma C, emojis, and so on ("about 90 fewer crates" when disabled). With `default-features=false`: **7** direct (caseless, finl_unicode, memchr-n, phf, rustc-hash, smallvec, typed-arena), about 11 total incl. unicode-normalization, tinyvec, phf_shared, siphasher, fearless_simd (+ proc-macro build deps for memchr-n). Build deps: entities, phf_codegen | **1** (`unicode-id`, no deps). Optional: log, serde |
| crates.io `crate_size` (compressed source, **weak proxy**) | 157 KB | 478 KB | 219 KB |
| Rust src (unpacked, my count) | 13.8k lines / 475 KB | 73.9k lines / 2.38 MB (includes in-tree tests) | 42.5k lines / 1.20 MB |
| Published compiled size | ~260 KB wasm (~100 KB gzip) for the parser in a wasm build (gety-ai/pulldown-cmark-wasm). The Arch package of the CLI binary is 872 KB installed | No published number found (unverified). One downstream estimate: dropping duplicate parsers saves "~600-900 KB" (an estimate, not a measurement) | No published number found (unverified) |

Sources:
- pulldown-cmark: crate source `src/lib.rs` `Options` bitflags; README https://github.com/pulldown-cmark/pulldown-cmark ; wasm size https://github.com/gety-ai/pulldown-cmark-wasm ; Arch package https://archlinux.org/packages/extra/x86_64/pulldown-cmark/ ; no-extended-autolink workarounds: https://github.com/Ask-Loft/loft/issues/10 , https://github.com/donnex/markcheck/issues/81
- comrak: README https://github.com/kivikakk/comrak (badges, Security section, Extensions); Cargo.toml https://github.com/kivikakk/comrak/blob/main/Cargo.toml ; options from `src/parser/options.rs`, `Sourcepos` from `src/nodes.rs`; "about 90 fewer crates, no Oniguruma C code" https://github.com/oalders/comrak-ffi/pull/3 ; estimate in https://github.com/sebastienrousseau/staticdatagen/issues/75
- markdown-rs: README https://github.com/wooorm/markdown-rs ; docs https://docs.rs/markdown/1.0.0 ; `Point` from `src/unist.rs`
- crates.io API: https://crates.io/api/v1/crates/pulldown-cmark , .../comrak , .../markdown

comrak optional features (Cargo.toml 1.4.0):
- `syntect` / `syntect-onig` / `syntect-fancy`. On native targets this enables syntect `default-themes`, `default-syntaxes`, `html`.
- `shortcodes` (dep `emojis`), `grid_table` (`unicode-width`), `serde`, `arbitrary`, `bon` (builder).
- `cli`: clap, shell-words, xdg, fmt2io, plus shortcodes, phoenix_heex, attributes, grid_table.
- `phoenix_heex`, `attributes` (no deps).
- **Always use `default-features = false`.**

Fit for a raw-text live-preview editor: pulldown-cmark's `into_offset_iter` byte ranges map directly to "hide/replace range" decorations. markdown-rs gives offsets on every mdast node. comrak gives line/column, which needs converting.

### B2. Code-block syntax highlighting, by size cost

| Option | What gets embedded | Concrete size numbers (source) | Notes |
|---|---|---|---|
| None / plain monospace | nothing | 0 | baseline |
| Tiny hand-written lexer (keywords, strings, comments, numbers for ~5-10 languages) | a few tables + one state machine | No primary source. My estimate is tens of KB (**unverified**) | Approximate. No nested grammars or embedded languages |
| syntect 5.3.0, `default-syntaxes` + `default-themes` | bincode+flate2 dumps: `default_newlines.packdump` 368 KB, `default.themedump` 5 KB (files in crate). two-face's table lists syntect's syntaxes at 360 KiB and themes at 5 KiB | yapi PR #160, measured: **stripped release binary +1.06 MB with onig**, 0.47 MB of it syntax definitions; onig_sys 28.7 KiB of .text. Some sources claim fancy-regex binaries are bigger: a Jade issue cited by search said +1.3 MB onig vs +2.6 MB fancy, but the page returns 404 (**unverified**). uutils: swapping onig for fancy-regex in `expr` gave +908 KB | `regex-onig` (default) builds the Oniguruma C lib; `regex-fancy` is pure Rust but "about half the speed" (README). yapi measured fancy 0.4 ms/line and 154 MB RSS vs onig 0.08 ms/line and 15 MB on TypeScript. Sublime grammars are old: "Rust syntax ... about 6 years old" (giallo README) |
| two-face 0.5.3 (bat's syntax set for syntect) | `syntax::extra_newlines()` 983 KiB (onig) / 959 KiB (fancy); themes 61 KiB | README: "expect a ~0.6MiB increase" over syntect's defaults. The linker drops unused assets | Adds TOML, TypeScript, Dockerfile and others missing from syntect defaults. Licence MIT/Apache-2.0 |
| giallo 0.6.0 (Keats; TextMate grammars + VS Code/Shiki themes) | `builtin.zst` dump, 1.42 MB in the 0.6.0 crate (README says "1.14 MiB compressed bitcode"), 220+ grammars, ~60 themes | README: tree-sitter was "easily adding 100MB+ to a binary for ~50 languages, compared to ~1MiB for 4x more languages with Giallo". No measured binary delta published (unverified) | **Licence EUPL-1.2** (copyleft, check before linking into a closed app). 0.6.0 source uses `fancy_regex` in oniguruma mode, so the README line about an onig fork is stale. The dump needs feature `dump` (pulls zstd, a C lib via zstd-sys, plus bitcode). Same output as VS Code |
| syntaxmate 0.3.0 (pure-Rust TextMate) | bundled catalog | README, measured whole stripped executables (lto fat, cu=1, panic abort): Rust+TOML+JSON **1.42 MB**; web set (HTML/CSS/JS/TS/TSX/JSON/MD) **2.24 MB**; full catalog **3.97 MB** | MIT, "no native Oniguruma dependency". Young crate |
| tree-sitter-highlight 0.27.2 + grammars | C parse tables per grammar | Generated `parser.c` (source, not binary): rust 6.5 MB, javascript 2.86 MB, python 3.44 MB (from crate tarballs). Compiled WASM per grammar (lumis `parser-sizes.json`): rust 1.12 MB, typescript 1.42 MB, cpp 3.49 MB, bash 1.41 MB, sql 2.48 MB, javascript 0.42 MB, python 0.46 MB, java 0.42 MB, c 0.65 MB, go 0.22 MB, yaml 0.20 MB, css 0.15 MB, json 0.01 MB, toml 0.03 MB; 121 grammars total 175 MB. Native: maki "~52 MB of the 140 MB unstripped build" for 36 grammars, "~96% parse tables"; harn: parse tables "41.4 MB of the binary's 75.1 MB .rodata" for 30 grammars, compress ~17:1. Keats (2024): "80MB minimum" for Zola's set | Most accurate, incremental parsing. Runtime core is about 0.2 MB (WASM figure from sentry-tui #93). Also needs a C compiler at build time. Grammar crates MIT |
| arborium 2.18.2 | tree-sitter grammars as `lang-*` features (~100) | same per-grammar costs as tree-sitter | `default = []` in the 2.18.2 Cargo.toml, though the repo README says ~70 permissive languages are on by default (discrepancy). MIT/Apache-2.0 |
| lumis 0.19.8 (formerly `autumnus`: crates.io `autumnus` 0.9.0 points at the lumis repo) | tree-sitter + Neovim themes, 110+ langs | per-grammar sizes as above (its own parser-sizes.json) | MIT |
| inkjet 0.11.1 | tree-sitter, 70+ langs | crate_size 24.5 MB; README: "over 23 million lines of C code" | **Archived 2025-09-04**; author points to autumnus/lumis |

Sources:
- syntect: README https://github.com/trishume/syntect ; crate assets/Cargo.toml (5.3.0)
- yapi measurements https://github.com/SkymanOne/yapi/pull/160
- uutils https://github.com/uutils/coreutils/pull/14329
- Jade (404 when fetched) https://github.com/grewek/Jade/issues/99
- two-face README https://codeberg.org/CosmicHarper/two-face (also https://docs.rs/two-face/latest/two_face/)
- giallo https://github.com/getzola/giallo and crate source `src/grammars/engine.rs` (fancy_regex); Keats on tree-sitter size https://github.com/getzola/zola/issues/1787#issuecomment-1458569776
- syntaxmate https://github.com/phongndo/syntaxmate
- lumis sizes https://raw.githubusercontent.com/leandrocp/lumis/main/parser-sizes.json , repo https://github.com/leandrocp/lumis
- maki https://github.com/tontinton/maki/issues/1918
- harn https://github.com/burin-labs/harn/pull/10574
- sentry-tui (WASM grammar sizes, tree-sitter core 0.20 MB) https://github.com/billyvg/sentry-tui/issues/93
- arborium https://github.com/bearcove/arborium
- inkjet https://github.com/Colonial-Dev/inkjet

Size ranking for code-block highlighting (cheapest first):
1. none, 0
2. hand lexer, ~tens of KB (est.)
3. syntect + trimmed syntax set, ~+0.6-1.1 MB (yapi: +1.06 MB onig incl. 0.47 MB syntaxes)
4. syntect defaults, ~+1.1-1.3 MB (est. from the above)
5. syntect + two-face, ~+0.6 MB more
6. giallo, ~1.1-1.4 MB dump + engine (binary delta unverified; EUPL)
7. syntaxmate, 1.4-4 MB whole exe
8. tree-sitter: 0.2 MB core + 0.2-3.5 MB per grammar

Everything else is measured by others on other projects. Each app should check with `cargo bloat` on its own build.
