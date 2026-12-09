use std::collections::HashMap;
use std::io::{BufReader, Cursor};

use betteroffice_xlsx::{CellRange, CellRef, DrawCmd, GridMeta, SheetId, Viewport, Workbook};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use zgx::canvas::{CanvasText, Path, Stroke};
use zgx::compose::prelude::*;
use zgx::scene::Rect;
use zip::ZipArchive;

use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W, Track, columns, rows};
use super::grid::{LAST_COL, LAST_ROW};
use super::paint::{overlap, paint};
use super::structure::Axis;
use crate::app::{App, Doc};

const DIVIDER: &str = "#8a8a8a";

pub type Views = HashMap<String, CellRef>;

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub fn views(bytes: &[u8]) -> Views {
    let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else { return Views::new() };
    let mut book = None;
    each_element(&mut zip, "_rels/.rels", |name, e| {
        if name == b"Relationship" && attr(e, b"Type").is_some_and(|t| t.ends_with("/officeDocument")) {
            book = attr(e, b"Target").map(|target| resolve("", &target));
        }
        book.is_none()
    });
    let Some(book) = book else { return Views::new() };
    let mut targets = HashMap::new();
    each_element(&mut zip, &rels_of(&book), |name, e| {
        if name == b"Relationship" && let (Some(id), Some(target)) = (attr(e, b"Id"), attr(e, b"Target")) {
            targets.insert(id, target);
        }
        true
    });
    let mut sheets = Vec::new();
    each_element(&mut zip, &book, |name, e| {
        if name == b"sheet" && let (Some(sheet), Some(id)) = (attr(e, b"name"), attr(e, b"id")) {
            sheets.push((sheet, id));
        }
        name != b"definedNames"
    });
    sheets
        .into_iter()
        .filter_map(|(sheet, id)| {
            let part = resolve(&book, targets.get(&id)?);
            Some((sheet, top_left(&mut zip, &part)?))
        })
        .collect()
}

fn top_left(zip: &mut Archive, part: &str) -> Option<CellRef> {
    let mut found = None;
    each_element(zip, part, |name, e| match name {
        b"sheetView" => {
            found = attr(e, b"topLeftCell").and_then(|at| CellRef::parse_a1(&at).ok());
            false
        }
        b"sheetData" => false,
        _ => true,
    });
    found
}

fn each_element(zip: &mut Archive, part: &str, mut visit: impl FnMut(&[u8], &BytesStart) -> bool) {
    let Ok(file) = zip.by_name(part) else { return };
    let mut reader = Reader::from_reader(BufReader::new(file));
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                if !visit(e.local_name().as_ref(), &e) {
                    return;
                }
            }
            Ok(Event::Eof) | Err(_) => return,
            _ => {}
        }
        buf.clear();
    }
}

fn attr(e: &BytesStart, name: &[u8]) -> Option<String> {
    let found = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == name)?;
    found.normalized_value(XmlVersion::Implicit1_0).ok().map(|value| value.into_owned())
}

fn rels_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn resolve(from: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    match from.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{target}"),
        None => target.to_string(),
    }
}

enum Round {
    Nearest,
    Up,
}

struct Piece {
    view: f32,
    shift: f32,
    from: f32,
    to: f32,
    tracks: (u32, u32),
}

pub struct Marks {
    pub rows: (u32, u32),
    pub cols: (u32, u32),
    pub range: bool,
    pub active: Option<CellRange>,
    pub color: zgx::scene::Color,
}

pub struct Pane<'a> {
    wb: &'a Workbook,
    sheet: SheetId,
    axis: Axis,
    lead: u32,
    pub first: u32,
    lead_at: f32,
    first_at: f32,
    engine_at: f32,
    room: f32,
    pub scroll: f32,
    pub limit: f32,
}

const MOST_FROZEN: f32 = 0.75;

impl<'a> Pane<'a> {
    fn new(wb: &'a Workbook, sheet: SheetId, axis: Axis, view: u32, frozen: u32, raw: f32, room: f32) -> Self {
        let mut pane = Pane { wb, sheet, axis, lead: 0, first: 0, lead_at: 0., first_at: 0., engine_at: 0., room, scroll: 0., limit: f32::INFINITY };
        pane.engine_at = pane.edge(frozen);
        let lead = if frozen > 0 { view } else { 0 };
        let (lead_at, first_at) = (pane.edge(lead), pane.edge(lead + frozen));
        if room <= 0. || first_at - lead_at <= room * MOST_FROZEN {
            (pane.lead, pane.first, pane.lead_at, pane.first_at) = (lead, lead + frozen, lead_at, first_at);
        }
        pane.scroll = pane.round(raw, Round::Nearest);
        pane
    }

    fn body_room(&self) -> f32 {
        self.room - self.frozen_extent()
    }

    fn last(&self) -> u32 {
        match self.axis {
            Axis::Cols => LAST_COL,
            Axis::Rows => LAST_ROW,
        }
    }

    fn edge(&self, at: u32) -> f32 {
        let last = self.last();
        let cell = match self.axis {
            Axis::Cols => CellRef::new(0, at.min(last)),
            Axis::Rows => CellRef::new(at.min(last), 0),
        };
        self.wb.cell_rect(self.sheet, cell).map_or(0., |r| match (self.axis, at > last) {
            (Axis::Cols, past) => r.x + if past { r.w } else { 0. },
            (Axis::Rows, past) => r.y + if past { r.h } else { 0. },
        })
    }

    fn round(&self, scroll: f32, how: Round) -> f32 {
        let target = self.first_at + scroll.max(0.);
        let (mut lo, mut hi) = (self.first.min(self.last()), self.last());
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if self.edge(mid) <= target { lo = mid } else { hi = mid - 1 }
        }
        let (below, above) = (self.edge(lo), self.edge(lo + 1));
        if above - below > self.body_room() {
            return target - self.first_at;
        }
        let snapped = match how {
            Round::Nearest if target - below <= above - target => below,
            Round::Up if below >= target => below,
            _ => above,
        };
        snapped - self.first_at
    }

    fn bounded(mut self, content: f32, reach: u32) -> Self {
        let end = content.max(self.edge(reach + 1));
        self.limit = self.round(end - self.first_at - self.body_room(), Round::Up);
        self
    }

    fn start(&self, scrolled: u32, view: u32) -> f32 {
        let at = if self.first > self.lead { scrolled } else { view };
        (self.edge(at) - self.first_at).max(0.)
    }

    pub fn frozen_extent(&self) -> f32 {
        self.first_at - self.lead_at
    }

    pub fn on_screen(&self, index: u32, at: f32) -> f32 {
        if index < self.first { at - self.lead_at } else { at - self.first_at + self.frozen_extent() - self.scroll }
    }

    pub fn revealed(&self, index: u32, start: f32, size: f32) -> f32 {
        if index < self.first {
            return self.scroll;
        }
        let at = start - self.first_at;
        let room = self.body_room();
        if at <= self.scroll && at + size >= self.scroll + room {
            self.scroll
        } else if at < self.scroll {
            at
        } else if at + size > self.scroll + room {
            self.round(at + size - room, Round::Up).min(at)
        } else {
            self.scroll
        }
    }

    fn pieces(&self, extent: f32) -> Vec<Piece> {
        let end = self.last() + 1;
        if self.first == self.lead {
            let view = (self.scroll - self.engine_at).max(0.);
            return vec![Piece { view, shift: view - self.scroll, from: 0., to: f32::INFINITY, tracks: (0, end) }];
        }
        let split = self.frozen_extent();
        let body = Piece { view: self.first_at - self.engine_at + self.scroll, shift: split - self.engine_at, from: split, to: f32::INFINITY, tracks: (self.first, end) };
        let frozen = Piece { view: 0., shift: -self.lead_at, from: 0., to: split, tracks: (self.lead, self.first) };
        [frozen, body].into_iter().filter(|p| p.from < extent).collect()
    }

    fn span(&self, piece: &Piece, (lo, hi): (u32, u32)) -> Option<(f32, f32)> {
        let (lo, hi) = (lo.max(piece.tracks.0), hi.min(piece.tracks.1 - 1));
        let place = |at: u32| self.edge(at) - piece.view + piece.shift;
        (lo <= hi).then(|| (place(lo), place(hi + 1)))
    }

    fn divider(&self) -> Option<f32> {
        (self.first > self.lead).then(|| self.frozen_extent())
    }
}

pub struct Panes<'a> {
    pub cols: Pane<'a>,
    pub rows: Pane<'a>,
}

impl Panes<'_> {
    pub fn draw(&self, canvas: &mut Canvas, texts: &mut Vec<CanvasText>, (w, h): (f32, f32), zoom: f32, marks: &Marks) -> Option<GridMeta> {
        let (width, height) = ((w - HEAD_W) / zoom, (h - HEAD_H) / zoom);
        let (across, down) = (self.cols.pieces(width), self.rows.pieces(height));
        let (mut col_tracks, mut row_tracks) = (Vec::new(), Vec::new());
        for (ri, r) in down.iter().enumerate() {
            for (ci, c) in across.iter().enumerate() {
                let viewport = Viewport { x: c.view, y: r.view, width: c.to.min(width) - c.shift, height: r.to.min(height) - r.shift };
                let mut list = self.cols.wb.display_list_for(self.cols.sheet, &viewport).ok()?;
                if zoom != 1. {
                    list = xlsx_render::scaled(list, zoom);
                }
                let grid = &list.grid;
                list.commands.retain(|cmd| !engine_divider(cmd, grid));
                let clip = Rect::new(HEAD_W + c.from * zoom, HEAD_H + r.from * zoom, (c.to.min(width) - c.from) * zoom, (r.to.min(height) - r.from) * zoom);
                paint(canvas, texts, &list.commands, (HEAD_W + c.shift * zoom, HEAD_H + r.shift * zoom), clip);
                self.mark(canvas, c, r, clip, zoom, marks);
                if ri == 0 {
                    col_tracks.extend(visible(columns(&list.grid), c, zoom));
                }
                if ci == 0 {
                    row_tracks.extend(visible(rows(&list.grid), r, zoom));
                }
            }
        }
        let stroke = |canvas: &mut Canvas, from: (f32, f32), to: (f32, f32)| {
            if let Ok(line) = Path::line(Point::new(from.0, from.1), Point::new(to.0, to.1)) {
                canvas.stroke(line, rgb(0x8a8a8a), Stroke { width: 2., ..Default::default() });
            }
        };
        if let Some(x) = self.cols.divider() {
            stroke(canvas, (HEAD_W + x * zoom, HEAD_H), (HEAD_W + x * zoom, h));
        }
        if let Some(y) = self.rows.divider() {
            stroke(canvas, (HEAD_W, HEAD_H + y * zoom), (w, HEAD_H + y * zoom));
        }
        Some(self.grid(col_tracks, row_tracks, zoom))
    }

    fn mark(&self, canvas: &mut Canvas, c: &Piece, r: &Piece, clip: Rect, zoom: f32, marks: &Marks) {
        let area = |cols: (u32, u32), rows: (u32, u32), grow: f32| {
            let ((x0, x1), (y0, y1)) = (self.cols.span(c, cols)?, self.rows.span(r, rows)?);
            let (left, top) = ((HEAD_W + x0 * zoom - grow).max(clip.x - 3.), (HEAD_H + y0 * zoom - grow).max(clip.y - 3.));
            let (right, bottom) = ((HEAD_W + x1 * zoom).min(clip.x + clip.width + 3.), (HEAD_H + y1 * zoom).min(clip.y + clip.height + 3.));
            (right > left && bottom > top).then(|| Rect::new(left, top, right - left, bottom - top))
        };
        if marks.range && let Some(box_) = area(marks.cols, marks.rows, 0.) {
            let zgx::scene::Color(cr, cg, cb, _) = marks.color;
            if let Some(inside) = overlap(box_, clip) {
                canvas.fill(Path::rectangle(inside), zgx::scene::Color(cr, cg, cb, 31));
            }
            outline(canvas, box_, 1., marks.color, clip);
        }
        if let Some(cell) = marks.active
            && let Some(box_) = area((cell.start.col, cell.end.col), (cell.start.row, cell.end.row), 1.)
        {
            outline(canvas, box_, 2., marks.color, clip);
        }
    }

    fn grid(&self, cols: Vec<Track>, rows: Vec<Track>, zoom: f32) -> GridMeta {
        let offsets = |t: &[Track]| t.first().map(|f| f.start).into_iter().chain(t.iter().map(|t| t.start + t.size)).collect();
        GridMeta {
            start_row: rows.first().map_or(0, |t| t.index),
            start_col: cols.first().map_or(0, |t| t.index),
            frozen_rows: self.rows.divider().map(|_| self.rows.first),
            frozen_cols: self.cols.divider().map(|_| self.cols.first),
            divider_x: self.cols.divider().map(|x| x * zoom),
            divider_y: self.rows.divider().map(|y| y * zoom),
            row_indices: Some(rows.iter().map(|t| t.index).collect()),
            col_indices: Some(cols.iter().map(|t| t.index).collect()),
            row_offsets: offsets(&rows),
            col_offsets: offsets(&cols),
            row_sizes: rows.iter().map(|t| t.size).collect(),
            col_sizes: cols.iter().map(|t| t.size).collect(),
            ..Default::default()
        }
    }
}

fn outline(canvas: &mut Canvas, r: Rect, width: f32, color: zgx::scene::Color, clip: Rect) {
    let half = width / 2.;
    let edges = [
        Rect::new(r.x - half, r.y - half, r.width + width, width),
        Rect::new(r.x - half, r.y + r.height - half, r.width + width, width),
        Rect::new(r.x - half, r.y - half, width, r.height + width),
        Rect::new(r.x + r.width - half, r.y - half, width, r.height + width),
    ];
    for edge in edges.into_iter().filter_map(|edge| overlap(edge, clip)) {
        canvas.fill(Path::rectangle(edge), color);
    }
}

fn visible(tracks: impl Iterator<Item = Track>, piece: &Piece, zoom: f32) -> impl Iterator<Item = Track> {
    let (shift, from, to) = (piece.shift * zoom, piece.from * zoom, piece.to * zoom);
    tracks.map(move |t| Track { start: t.start + shift, ..t }).filter(move |t| t.start + t.size > from && t.start < to)
}

fn engine_divider(cmd: &DrawCmd, grid: &GridMeta) -> bool {
    matches!(cmd, DrawCmd::Line { x1, y1, x2, y2, color, clip: None, .. }
        if &**color == DIVIDER
            && ((x1 == x2 && Some(*x1) == grid.divider_x) || (y1 == y2 && Some(*y1) == grid.divider_y)))
}

impl App {
    pub fn sheet_view(&self, doc: &Doc) -> CellRef {
        let sheet = doc.wb.sheet(self.sheet_id()).map(|s| s.name.clone()).ok();
        sheet.and_then(|name| doc.views.get(&name).copied()).unwrap_or(CellRef::new(0, 0))
    }

    pub fn panes<'a>(&self, doc: &'a Doc) -> Option<Panes<'a>> {
        let sheet = self.sheet_id();
        let info = doc.wb.sheet_info_for(sheet).ok()?;
        let view = self.sheet_view(doc);
        let (x, y) = self.scroll.get();
        let zoom = self.zoom.get();
        let (room_x, room_y) = self.viewport.get();
        let s = self.selection.get();
        let reach = |at: u32, to: u32, last: u32| if to == last { at } else { at.max(to) };
        Some(Panes {
            cols: Pane::new(&doc.wb, sheet, Axis::Cols, view.col, info.frozen_cols, x, room_x / zoom).bounded(info.content_width, reach(s.cell.1, s.extent.1, LAST_COL)),
            rows: Pane::new(&doc.wb, sheet, Axis::Rows, view.row, info.frozen_rows, y, room_y / zoom).bounded(info.content_height, reach(s.cell.0, s.extent.0, LAST_ROW)),
        })
    }

    pub fn snapped_scroll(&self) -> Option<(f32, f32)> {
        let doc = self.doc.borrow();
        self.panes(doc.as_ref()?).map(|panes| (panes.cols.scroll, panes.rows.scroll))
    }

    pub fn reset_scroll(&self) {
        let start = {
            let doc = self.doc.borrow();
            doc.as_ref().and_then(|doc| {
                let view = self.sheet_view(doc);
                let at = doc.wb.model().sheets.get(self.sheet_id().0 as usize)?.freeze_pane.map_or(view, |pane| pane.top_left);
                let panes = self.panes(doc)?;
                Some((panes.cols.start(at.col, view.col), panes.rows.start(at.row, view.row)))
            })
        };
        self.scroll.set(start.unwrap_or((0., 0.)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(parts: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_each_sheets_view_origin() {
        let bytes = package(&[
            ("_rels/.rels", r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="P&amp;L" sheetId="1" r:id="rId1"/><sheet name="Wide" sheetId="2" r:id="rId2"/></sheets></workbook>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetViews><sheetView topLeftCell="B1"><pane xSplit="5" ySplit="2" topLeftCell="G3" state="frozen"/></sheetView></sheetViews><sheetData/></worksheet>"#),
            ("xl/worksheets/sheet2.xml", r#"<worksheet><sheetViews><sheetView topLeftCell="C4"/></sheetViews><sheetData/></worksheet>"#),        ]);
        let expected = Views::from([("P&L".to_string(), CellRef::new(0, 1)), ("Wide".to_string(), CellRef::new(3, 2))]);
        assert_eq!(views(&bytes), expected);
    }

    fn workbook(pane: &str, cols: &str, rows: &str) -> Workbook {
        let sheet = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0">{pane}</sheetView></sheetViews><cols>{cols}</cols><sheetData>{rows}</sheetData></worksheet>"#
        );
        let bytes = package(&[
            ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#),
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#),
            ("xl/styles.xml", r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellXfs count="2"><xf fontId="0" fillId="0" borderId="0"/><xf fontId="0" fillId="0" borderId="0" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf></cellXfs></styleSheet>"#),
            ("xl/worksheets/sheet1.xml", &sheet),
        ]);
        Workbook::open_recalculated(&bytes, crate::app::options()).unwrap()
    }

    fn tall_report() -> Workbook {
        let heights = [16.5, 16.5, 82.5, 78.75, 150., 150., 435., 520., 664., 480., 600., 550.];
        let rows: String = (1..=74)
            .map(|r| {
                let height = heights.get(r - 1).copied().unwrap_or(if r >= 72 { 150. } else { 170. });
                format!(r#"<row r="{r}" ht="{height}" customHeight="1"><c r="CM{r}" t="inlineStr"><is><t>x</t></is></c></row>"#)
            })
            .collect();
        let cols = r#"<col min="1" max="47" width="28" customWidth="1"/><col min="48" max="91" width="16" customWidth="1"/>"#;
        workbook(r#"<pane xSplit="47" ySplit="4" topLeftCell="AV5" state="frozen"/>"#, cols, &rows)
    }

    fn rect(wb: &Workbook, row: u32, col: u32) -> betteroffice_xlsx::Rect {
        wb.cell_rect(SheetId(0), CellRef::new(row, col)).unwrap()
    }

    #[test]
    fn frozen_columns_wider_than_the_window_scroll_with_the_sheet() {
        let wb = tall_report();
        let room = 1200.;
        let cols = Pane::new(&wb, SheetId(0), Axis::Cols, 0, 47, 0., room).bounded(wb.sheet_info_for(SheetId(0)).unwrap().content_width, 0);
        assert_eq!(cols.frozen_extent(), 0.);
        let cm = rect(&wb, 0, 90);
        assert!(cols.limit + room >= cm.x + cm.w, "CM can be scrolled into view");
        let shown = Pane::new(&wb, SheetId(0), Axis::Cols, 0, 47, cols.revealed(90, cm.x, cm.w), room);
        let left = shown.on_screen(90, cm.x);
        assert!(left >= 0. && left + cm.w <= room, "revealing CM shows all of it");
        let ba = rect(&wb, 0, 52).x;
        assert_eq!(Pane::new(&wb, SheetId(0), Axis::Cols, 0, 47, ba + 5., room).scroll, ba);
        let panes = Panes { cols: shown, rows: Pane::new(&wb, SheetId(0), Axis::Rows, 0, 4, 0., 600.) };
        let marks = Marks { rows: (0, 0), cols: (0, 0), range: false, active: None, color: rgb(0) };
        let grid = panes.draw(&mut Canvas::new(), &mut Vec::new(), (room + HEAD_W, 600. + HEAD_H), 1., &marks).unwrap();
        let on_screen: Vec<u32> = super::super::geometry::columns(&grid).map(|t| t.index).collect();
        assert!(on_screen.contains(&90) && on_screen.iter().all(|&col| col >= 47), "{on_screen:?}");
    }

    #[test]
    fn rows_taller_than_the_view_scroll_by_pixels_and_others_snap() {
        let wb = tall_report();
        let room = 600.;
        let at = |raw: f32| Pane::new(&wb, SheetId(0), Axis::Rows, 0, 4, raw, room);
        let frozen = rect(&wb, 4, 0).y;
        assert_eq!(at(0.).frozen_extent(), frozen);
        let row7 = rect(&wb, 6, 0);
        assert!(row7.h > room - frozen);
        assert_eq!(at(row7.y - frozen + 100.).scroll, row7.y - frozen + 100.);
        let row20 = rect(&wb, 19, 0);
        assert!(row20.h < room - frozen);
        assert_eq!(at(row20.y - frozen + 10.).scroll, row20.y - frozen);
        assert_eq!(at(row7.y - frozen + 100.).revealed(7, rect(&wb, 7, 0).y, rect(&wb, 7, 0).h), rect(&wb, 7, 0).y - frozen);
        assert_eq!(at(row7.y - frozen + 100.).revealed(6, row7.y, row7.h), row7.y - frozen + 100.);
        let limit = at(0.).bounded(wb.sheet_info_for(SheetId(0)).unwrap().content_height, 0).limit;
        let last = rect(&wb, 73, 0);
        let bottom = at(limit).on_screen(73, last.y) + last.h;
        assert!(bottom <= room && bottom > room - last.h, "row 74 ends in view at the limit");
    }

    #[test]
    fn a_row_scrolled_under_the_frozen_rows_is_hit_only_where_it_shows() {
        use super::super::geometry::{rows, track_at};
        let wb = tall_report();
        let (w, h) = (1200. + HEAD_W, 600. + HEAD_H);
        let frozen = rect(&wb, 4, 0).y;
        let row7 = rect(&wb, 6, 0);
        let panes = Panes {
            cols: Pane::new(&wb, SheetId(0), Axis::Cols, 0, 47, 0., w - HEAD_W),
            rows: Pane::new(&wb, SheetId(0), Axis::Rows, 0, 4, row7.y - frozen + 300., h - HEAD_H),
        };
        let marks = Marks { rows: (0, 0), cols: (0, 0), range: false, active: None, color: rgb(0) };
        let grid = panes.draw(&mut Canvas::new(), &mut Vec::new(), (w, h), 1., &marks).unwrap();
        let row8_top = frozen + row7.h - 300.;
        assert_eq!(track_at(rows(&grid), row8_top + 1.).map(|t| t.index), Some(7));
        assert_eq!(track_at(rows(&grid), row8_top - 1.).map(|t| t.index), Some(6));
        assert_eq!(track_at(rows(&grid), frozen - 1.).map(|t| t.index), Some(3));
    }

    #[test]
    fn wrapped_text_draws_only_the_lines_that_fit_in_its_cell() {
        let wb = workbook("", "", r#"<row r="1" ht="20" customHeight="1"><c r="A1" s="1" t="inlineStr"><is><t>first
second
third</t></is></c></row>"#);
        let panes = Panes {
            cols: Pane::new(&wb, SheetId(0), Axis::Cols, 0, 0, 0., 800.),
            rows: Pane::new(&wb, SheetId(0), Axis::Rows, 0, 0, 0., 400.),
        };
        let marks = Marks { rows: (0, 0), cols: (0, 0), range: false, active: None, color: rgb(0) };
        let mut texts = Vec::new();
        panes.draw(&mut Canvas::new(), &mut texts, (800. + HEAD_W, 400. + HEAD_H), 1., &marks).unwrap();
        let drawn: Vec<&str> = texts.iter().map(|t| &*t.text).collect();
        assert_eq!(drawn, ["first"]);
    }

    #[test]
    fn a_frozen_column_that_fits_stays_frozen_and_snaps() {
        let wb = workbook(r#"<pane xSplit="1" topLeftCell="B1" state="frozen"/>"#, "", r#"<row r="1"><c r="Z1" t="inlineStr"><is><t>x</t></is></c></row>"#);
        let (b, c) = (rect(&wb, 0, 1), rect(&wb, 0, 2));
        let cols = Pane::new(&wb, SheetId(0), Axis::Cols, 0, 1, c.x - b.x - 5., 800.);
        assert_eq!(cols.frozen_extent(), b.x);
        assert_eq!(cols.scroll, c.x - b.x);
    }
}
