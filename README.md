# Offlet

A small, fast native app for opening and editing office files on Windows, without Microsoft Office.

Version 1 opens `.xlsx` workbooks: every sheet, with their formatting, formulas recalculated, and edits saved back without touching anything you didn't change.

`.docx` documents show page by page, with headers, footers, tables and pictures as Word lays them out; they are view-only for now.

It also shows `.pdf` files: every page, zoomable, with search and text you can select and copy.

Built on [BetterOffice](https://github.com/openooxml/betteroffice) for reading, calculating and saving workbooks, [hayro](https://github.com/LaurenzV/hayro) for rendering PDFs, and [zgx](https://github.com/zeronsh/zgx) for the window and drawing.

## Build

```sh
cargo build --release
```

The app is `target/release/offlet.exe`. Run it, or open an `.xlsx` with it: `offlet.exe "Budget.xlsx"`.

## Open files with Offlet

Offlet adds itself to **Open with** for `.xlsx`, `.docx`, `.pptx` and `.pdf` files each time it starts (for your Windows user only; no admin rights needed). To make it the default, right-click a file, choose **Open with → Choose another app**, pick Offlet and tick **Always**.

To remove it from Open with: `offlet.exe --unregister`.

## License

Apache-2.0

Icons are from [Lucide](https://lucide.dev), ISC License, Copyright (c) Lucide Contributors.

PDFs are drawn by [hayro](https://github.com/LaurenzV/hayro), Apache-2.0 OR MIT. It includes the Foxit standard PDF fonts from PDFium, BSD-3-Clause License, Copyright 2014 PDFium Authors.
