# Spec: Markdown files and Word editing

Status: approved 2026-12-09. Each ticket is a GitHub issue labelled `markdown`, `word` or `shared`.

## Goals

1. Offlet opens and edits `.md` files Notion-style: you see and edit the formatted result, never the symbols. Saving rewrites only the blocks you changed.
2. Offlet edits `.docx` files, covering as much of what Word does as BetterOffice 0.6.0 allows. It saves edits and keeps everything the user didn't touch.

Non-goals for now:
- Markdown features outside CommonMark + GFM, such as math, Mermaid and wikilinks.
- Word features that BetterOffice has no API for. These are listed at the end as later epics.

## Shared groundwork (ticket S0, lands first)

Save, Save As, dirty tracking and close prompts are xlsx-only today (`src/app.rs`). Both tracks need them per format, so one small ticket generalises them before anything else starts:

- `Format` gains `extensions()` (Markdown has `md`, `markdown`, `mdown`, `mkd`), and `register.rs` registers each extension.
- `App` holds the open document as one enum (`Workbook`, `Markdown`, `Word`, `Deck`, `Pdf`) instead of separate fields. Save, Save As, the dirty flag and close prompts dispatch on it.
- The title-bar Save button shows for every editable format.
- The undo-depth dirty tracking from commit `1216767` becomes the rule for all formats: undoing back to the saved state clears the dot.

After S0, each track's tickets live in their own folder (`src/markdown/`, `src/docx/`). Only one later ticket per track touches `app.rs` or `ui.rs`.

## Markdown

### Behaviour

- **One view, Notion-style.** The file opens formatted, and you edit that formatted view directly. The markdown symbols are never shown.
  - Blocks: headings, paragraphs, bullet, numbered and task lists (clickable checkboxes), quotes, code blocks with colours, tables, images, horizontal rules, footnotes. YAML front matter appears as a muted "Properties" block.
  - Inline: bold, italic, strikethrough, inline code, links.
  - Typing shortcuts: `# ` to `###### ` for headings, `- ` or `* ` for bullets, `1. ` for numbers, `[] ` for checkboxes, `> ` for quotes, three backticks for code, `---` for a rule. Ctrl+B, Ctrl+I, Ctrl+E (inline code) and Ctrl+K (link) work on the selection.
  - A `/` menu inserts any block type.
  - Enter, Backspace at the start of a block, and Tab/Shift+Tab in lists behave as in Notion.
  - Undo and redo, copy and paste (pasting markdown or rich text from a browser becomes blocks), zoom, and Ctrl+F.
  - Long files scroll smoothly: blocks off screen aren't laid out.
- **Show markdown** (Ctrl+/) switches to the raw text for anyone who wants it. Edits made there are kept exactly.
- Very large files (over about 5 MB) open in raw text.

### Saving: rewrite only what changed

- Every block remembers the exact source text it came from.
- On save, unchanged blocks are written back byte for byte. Only edited or new blocks are written fresh, in the style the rest of the file uses: the same bullet character, emphasis marker and code fence.
- So opening and saving with no edits writes byte-identical content, and fixing one typo changes one paragraph.
- Markdown that the editor can't represent (raw HTML, unusual constructs) becomes a "raw" block. It shows as text, edits as text, and saves exactly as typed.

### File fidelity

- The BOM, UTF-16 encoding and CRLF line endings are kept.
- A file with mixed line endings saves with its majority ending, and Offlet says so once.
- A file that isn't valid UTF-8 opens read-only, with a notice.
- If another program changed the file since it was opened, Save asks whether to overwrite or reload.

### Safety

- Raw HTML shows as text. Markdown never uses a webview or runs scripts.
- **Links:**
  - http, https and mailto links open in the default program.
  - `#heading` links scroll to that heading.
  - Links to `.md` and office files open in Offlet.
  - Links to any other local file never launch it: they offer "Show in folder" and "Copy path".
  - Network paths (`\\server\...`) and other link types (`javascript:`, `data:` and so on) are never opened or even touched, since on Windows just reading a network path sends the user's login hashes to that server. Offlet offers only to copy them.
- **Images:**
  - Local images load automatically, with size caps.
  - Remote images stay as placeholders until the user clicks "Load images from <host>".

### Size

pulldown-cmark adds a few hundred KB. Code colouring starts as a small hand-written highlighter of tens of KB. Images decode through zgx-gpu, which Offlet already links.

### Tickets (markdown track)

| # | Ticket | Depends on |
|---|---|---|
| M1 | Format plumbing: `Format::Markdown`, Open with for 4 extensions, open dialog filter, stub modules, pulldown-cmark dependency | S0 |
| M2 | File model: read and write with BOM, encoding and line-ending fidelity, and a changed-on-disk check. Has round-trip tests. | M1 |
| M3 | Parser: blocks and inline runs with source byte ranges, GitHub heading slugs, `www.` autolinks | M1 |
| M4 | Links and images: target classification, the safety rules above, the image loader, the remote-image gate. Has tests over hostile inputs. | M1 |
| M5 | Code-block highlighter for about 15 common languages, with light and dark colours | M1 |
| M0 | **Spike**: a rich-text block on zgx 0.2.1 (styled runs with no visible markers, caret and selection across runs, typing inside bold extending it, Vietnamese input) plus a list of 200 blocks scrolling. Go/no-go and any zgx changes needed. | none |
| M6 | Block model and save: blocks with their source ranges, edits to blocks, writing unchanged blocks byte for byte and edited ones in the file's own style. Round-trip tests. | M2, M3 |
| M7 | Block editor: the Notion-style view, typing shortcuts, the `/` menu, lists, checkboxes, tables, images, code blocks, undo, clipboard | M0, M4, M5, M6 |
| M8 | Wiring: Save, dirty, Show markdown toggle, notices | M2, M7 |

Later: drag handles to move blocks, table editing beyond typing in cells, math.

## Word editing

### What v1 covers

Most of this is BetterOffice API plus Offlet UI:

- **Typing and the caret:**
  - Click to place the caret, drag to select, double-click for a word, triple-click for a paragraph.
  - Arrow keys, Home and End, Ctrl+arrows, Page Up and Page Down.
  - Typing, Backspace and Delete across paragraphs, Enter, Shift+Enter, Tab.
  - Vietnamese and Chinese input methods.
- **Character formatting:** bold, italic, underline, strikethrough, subscript and superscript, font, size, colour, highlight, clear formatting.
- **Paragraph formatting:** alignment, indent, line and paragraph spacing, applying existing styles (Heading 1 and so on), bullets and numbering with Tab and Shift+Tab for levels.
- **Editing basics:**
  - Undo and redo.
  - Cut, copy and paste, keeping formatting from Word or browsers where possible.
  - Find and replace.
  - Zoom, plus a navigation pane of headings.
- **Save and Save As.** These keep every part of the file the user didn't touch, and warn if anything would be dropped.

### v1.1, also on BetterOffice APIs

- **Tables:** insert, add or remove rows and columns, merge and split cells, borders, shading.
- **Images:** insert from a file or the clipboard, resize, text wrapping.
- **Page setup:** margins, orientation and size, plus page and section breaks.
- **Headers, footers and notes:** editing the text of existing ones.
- **Review:** Track Changes on and off, accepting and rejecting changes, and comments (add, reply, resolve, delete).

### How it works

- Pages are drawn directly from BetterOffice's layout output on a zgx canvas, the way slides already are. This replaces the current page pictures.
- Every edit goes through BetterOffice's editing engine. It re-lays out only the paragraphs that changed.
- Clicks map to text positions through BetterOffice's hit testing, and the caret and selection come from its caret and range rectangles.
- Typing goes through a hidden text box at the caret, the same trick the spreadsheet cell editor uses. That's what makes input methods work.
- The current page-picture viewer stays as a read-only fallback until the editor is solid.

### The big risk: saving

BetterOffice has a good writer that changes only what's needed. But it has no Rust code to turn an edited document back into the form that writer takes; BetterOffice's JavaScript package does that step. Offlet has to write this conversion itself. So the track starts with a spike that proves it, along with typing speed, before the rest is built.

### Tickets (Word track)

| # | Ticket | Depends on |
|---|---|---|
| W0 | **Spike**, throwaway branch. On a 30–50 page generated document: open time; 200 keystrokes with p50 and p95 relayout time (target under 16 ms); click-to-caret round trip; a minimal save of edited text, formatting, a new paragraph, a table cell and a comment, reopened with nothing dropped. Also measures painting glyphs as cached outline paths. | S0 |
| W0b | **Input-method spike:** a hidden text box over a canvas, typed with Windows Vietnamese Telex, Unikey and Microsoft Pinyin | none |
| W1 | Engine host: open, fonts, relayout, display list, hit test, caret and range rectangles, vertical moves | W0 |
| W2 | App wiring: Word goes to the editor, plus Save, Save As and dirty state | W1 interface, S0 |
| W3 | Canvas painter: the display list drawn on a zgx canvas, compared against BetterOffice's own PNGs | W1 types |
| W4 | Save: the edited document converted to BetterOffice's writer format (body, headers, footers, notes, numbering, media). Starts right after W0. | W0, W1 |
| W5 | Undo and redo, with saved-state tracking | W1 |
| W6 | Page view, caret, selection and keyboard navigation | W1, W3 |
| W7 | Typing and input methods | W6, W5, W0b |
| W8 | Formatting toolbar: character, paragraph, styles, lists | W6 |
| W9 | Clipboard (text, HTML and RTF in; text, HTML and RTF out) | W6 |
| W10 | Find and replace | W6 |
| W11 | Navigation pane and zoom presets | W6 |
| W12–W16 | v1.1: tables, images, page setup, headers/footers/notes, review | W6 to W8, W4 |

### Later epics (BetterOffice has no API; each needs its own spike)

- creating and modifying styles
- fields and tables of contents
- shapes and text boxes
- bookmarks
- inserting footnotes
- creating headers
- columns
- spell checking (Vietnamese and English dictionaries)
- PDF export
- RTF and HTML import

## Running the work without overloading the laptop

- **One build folder.** Every worktree builds into a single shared target folder, and cargo's lock makes builds queue instead of running at once. Builds run at below-normal priority.
- **Two agents at a time on the laptop.** Usually that's one per track. Tests that don't need a window run in GitHub Actions when possible.
- **One test window at a time across all agents,** enforced by a lock file. Each check closes its window right away. Agents wait while the user is active.
- **Generated files only.** Agents test on documents they make themselves, never the user's files, and restore Open with after every dev-build run.
- **How work lands:** each ticket is a GitHub issue and a branch. The PR shows the real run.

## Order

1. S0, then M0 and M1 alongside W0 and W0b.
2. Markdown: M2 to M5 in parallel, then M6, then M7, then M8. Markdown v1 is releasable before Word.
3. Word: W1 and W2, then W3 to W5, then W6, then W7 to W11. After that, v1.1.
