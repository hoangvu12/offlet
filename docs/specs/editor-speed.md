# Editor speed: stop redrawing text that only moved

Research behind this plan: [research/editor-architecture.md](research/editor-architecture.md).

## Goal

On the 34-page test document (`spike/docx-save:examples/docx_spike_gen.py`, 40 sections):

| Action | 0.2.4 under WARP | Target |
|---|---|---|
| Typed letter, body or table cell | ~33 ms | ≤ 35 ms (met) |
| Enter, Backspace that merges paragraphs | ~330 ms | ≤ 60 ms |
| First key after scrolling to a page | ~1.2 s | same as any key |
| First key after picking a new font | ~2 s | ≤ 60 ms; the full relayout runs at the pause |
| Markdown keystroke, 1 MB file | not measured | ≤ 16 ms |

All timings are from key to the last changed pixel, measured on GitHub's hosted Windows runners (WARP). The baseline (main) and the branch run in the same job, alternating. A real-GPU check on a desktop is recorded separately whenever one is done.

## Work items

Each item is a GitHub issue labelled `speed`.

1. **E0 Measure the Enter frame.** Split the ~270 ms WARP spends after the engine hands over an Enter. The split is between rasterizing on the CPU, uploading textures, and compositing. The split decides how much E2 and E3 can each remove.
2. **E1 Patch a canvas after a pan (zgx).** `CanvasCache::patch` refuses when the view changed, even when only the pan did. The fix draws the change in the coordinates the raster was made in. This fixes the first key after scrolling.
3. **E2 One canvas per paragraph group (Offlet).** Revive branch `docx-lag-paint-layers`. Paragraphs below an Enter keep their commands and only change position, so zgx moves their rasters without redrawing them. Short paragraphs can be merged into bands to keep the canvas count low. Tops are snapped to device pixels.
4. **E3 Treat "content moved down" as a GPU copy (zgx).** Reuse zgx's scroll copy for a canvas region that moved by whole pixels. It must exclude the footer, footnotes, floats and overlays. Start it after E0 and E2, and only if Enter is still above target.
5. **F1 Patch now, relayout at the pause, for a new font.** Measure only the edited paragraphs with the new font, rebuild the visible page, and defer the full relayout to the pause, as #92 does for Enter. F3, the general fix inside BetterOffice (`relayout_with_new_faces` drops every measurement when the font set changes), is noted here and not filed upstream.
6. **L1 Don't block keys on the pause relayout.** The full layout at the pause takes ~1.9 s, and a key pressed during it waits. Either make that layout interruptible or run it so a new key preempts it. If BetterOffice can't be interrupted, report what's needed.
7. **M1–M4 Markdown per-key cost.**
   - Measure 100 KB, 1 MB and 5 MB files first.
   - Then reparse only the edited blocks, with a full reparse for fences, list or quote markers, setext underlines and reference definitions.
   - Take the edited range from the text box instead of diffing the whole text.
   - Keep an index of table and image blocks for `place()`.

## Rules for every item

- The smallest change that meets the target, with before and after numbers from the same runner job.
- A test of observable behaviour where there's a cheap path.
- zgx changes go on the fork's `offlet` branch, with an Offlet PR that bumps the pinned rev.
- BetterOffice is not forked or patched without the owner's OK.
- What wasn't measured (a real GPU, the real window) is reported as unverified.
