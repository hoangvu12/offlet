# Offlet

A small, fast native app for opening and editing office files on Windows, without Microsoft Office.

Version 1 opens `.xlsx` workbooks: every sheet, with their formatting, formulas recalculated, and edits saved back without touching anything you didn't change.

`.docx` documents show page by page, with headers, footers, tables and pictures as Word lays them out; they are view-only for now.

It also shows `.pdf` files: every page, zoomable, with search and text you can select and copy.

Built on [BetterOffice](https://github.com/openooxml/betteroffice) for reading, calculating and saving workbooks, [hayro](https://github.com/LaurenzV/hayro) for rendering PDFs, and [zgx](https://github.com/zeronsh/zgx) for the window and drawing.

## Install

Download `offlet.exe` from the [latest release](https://github.com/hoangvu12/offlet/releases/latest) and put it in a folder your Windows user can write to, such as `%LOCALAPPDATA%\Programs\Offlet`. Windows may warn that the file is from an unknown publisher the first time you run it, because it isn't code-signed.

Offlet keeps itself up to date. Each time it starts, it checks for a newer release, downloads it in the background and checks it against the release's SHA-256. A **Restart to update** button then appears in the title bar. If you don't press it, the new version starts next time you open Offlet.

## Build

```sh
cargo build --release
```

The app is `target/release/offlet.exe`. Run it, or open an `.xlsx` with it: `offlet.exe "Budget.xlsx"`. Builds you make yourself don't update themselves; only release builds, which set `OFFLET_UPDATES`, do.

## Release

Bump `version` in `Cargo.toml`, merge it, then push a matching tag:

```sh
git tag v0.2.0
git push origin v0.2.0
```

GitHub Actions builds `offlet.exe` and publishes it as a release. Every copy of Offlet picks it up the next time it starts.

## Open files with Offlet

Offlet adds itself to **Open with** for `.xlsx`, `.docx`, `.pptx` and `.pdf` files each time it starts (for your Windows user only; no admin rights needed). To make it the default, right-click a file, choose **Open with → Choose another app**, pick Offlet and tick **Always**.

To remove it from Open with: `offlet.exe --unregister`.

## License

Apache-2.0

Icons are from [Lucide](https://lucide.dev), ISC License, Copyright (c) Lucide Contributors.

PDFs are drawn by [hayro](https://github.com/LaurenzV/hayro), Apache-2.0 OR MIT. It includes the Foxit standard PDF fonts from PDFium, BSD-3-Clause License, Copyright 2014 PDFium Authors.
