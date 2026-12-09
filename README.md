# Offlet

Offlet is a Windows app that opens office files without Microsoft Office.

![Offlet showing a budget workbook](assets/screenshot.png)

| File | What you can do |
|---|---|
| Excel `.xlsx` | View and edit every sheet. Formulas recalculate when you change a cell. Saving keeps everything you didn't change. |
| Word `.docx` | View page by page, laid out the way Word lays it out. |
| PowerPoint `.pptx` | View slides and present them full screen. |
| PDF `.pdf` | View, zoom, search, and select and copy text. |

Workbooks use Excel's keyboard shortcuts. You enter formulas as in Excel: type `=`, then click or drag over the cells you want.

## Install

Download `offlet.exe` from the [latest release](https://github.com/hoangvu12/offlet/releases/latest). Put it in a folder your Windows user can write to, such as `%LOCALAPPDATA%\Programs\Offlet`. The first time you run it, Windows may warn that it comes from an unknown publisher, because it isn't code-signed.

Offlet updates itself. Each time Offlet starts, it looks for a newer release on GitHub. If one exists, Offlet downloads it in the background and verifies its SHA-256 checksum. A **Restart to update** button then appears in the title bar. If you don't click it, you get the new version the next time you open Offlet.

## Open files with Offlet

Each time it starts, Offlet adds itself to **Open with** for `.xlsx`, `.docx`, `.pptx` and `.pdf` files. It does this for your Windows user only, so it needs no admin rights. To make Offlet the default, right-click a file, choose **Open with**, then **Choose another app**, pick Offlet and tick **Always**.

To remove Offlet from **Open with**, run `offlet.exe --unregister`.

## Build

```sh
cargo build --release
```

This builds `target/release/offlet.exe`. Run it, or pass it a file: `offlet.exe "Budget.xlsx"`.

Builds you make yourself don't update themselves. Only release builds do, because the release workflow sets `OFFLET_UPDATES`.

## Release

Bump `version` in `Cargo.toml`, merge it, then push a matching tag:

```sh
git tag v0.2.1
git push origin v0.2.1
```

GitHub Actions builds `offlet.exe` and publishes the release. Every installed copy of Offlet downloads it the next time it starts.

## License

Apache-2.0

Offlet uses [BetterOffice](https://github.com/openooxml/betteroffice) to read, calculate and save office files, [hayro](https://github.com/LaurenzV/hayro) to draw PDFs, and [zgx](https://github.com/zeronsh/zgx) for its window and drawing.

Icons are from [Lucide](https://lucide.dev), ISC License, Copyright (c) Lucide Contributors.

hayro is licensed Apache-2.0 OR MIT. It includes the Foxit standard PDF fonts from PDFium, BSD-3-Clause License, Copyright 2014 PDFium Authors.
