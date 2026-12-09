# Offlet

A small, fast Windows app for opening office files without Microsoft Office.

![Offlet showing a budget workbook](assets/screenshot.png)

| File | What you can do |
|---|---|
| Excel `.xlsx` | View and edit every sheet. Formulas recalculate when you change a cell, and saving keeps everything you didn't change. |
| Word `.docx` | View page by page, laid out the way Word does it. |
| PowerPoint `.pptx` | View slides and present them full screen. |
| PDF `.pdf` | View, zoom, search, and select and copy text. |

Workbooks use Excel's keyboard shortcuts, and you enter formulas the same way: type `=`, then click or drag over the cells you want.

## Install

Download `offlet.exe` from the [latest release](https://github.com/hoangvu12/offlet/releases/latest) and put it in a folder your Windows user can write to, such as `%LOCALAPPDATA%\Programs\Offlet`. The first time you run it, Windows may warn that it comes from an unknown publisher, because it isn't code-signed.

Offlet updates itself. Each time it starts, it checks for a newer release, downloads it in the background and checks its SHA-256. **Restart to update** then appears in the title bar. If you don't click it, you get the new version the next time you open Offlet.

## Open files with Offlet

Each time it starts, Offlet adds itself to **Open with** for `.xlsx`, `.docx`, `.pptx` and `.pdf` files, for your Windows user only, without admin rights. To make it the default, right-click a file, choose **Open with → Choose another app**, pick Offlet and tick **Always**.

To remove it from Open with, run `offlet.exe --unregister`.

## Build

```sh
cargo build --release
```

This builds `target/release/offlet.exe`. Run it, or pass it a file: `offlet.exe "Budget.xlsx"`. Builds you make yourself don't update themselves; only release builds, which set `OFFLET_UPDATES`, do.

## Release

Bump `version` in `Cargo.toml`, merge it, then push a matching tag:

```sh
git tag v0.2.1
git push origin v0.2.1
```

GitHub Actions builds `offlet.exe` and publishes the release. Every copy of Offlet picks it up the next time it starts.

## License

Apache-2.0

Offlet is built on [BetterOffice](https://github.com/openooxml/betteroffice) for reading, calculating and saving office files, [hayro](https://github.com/LaurenzV/hayro) for PDFs, and [zgx](https://github.com/zeronsh/zgx) for the window and drawing.

Icons are from [Lucide](https://lucide.dev), ISC License, Copyright (c) Lucide Contributors.

hayro is Apache-2.0 OR MIT. It includes the Foxit standard PDF fonts from PDFium, BSD-3-Clause License, Copyright 2014 PDFium Authors.
