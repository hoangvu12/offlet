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
    first: u32,
    lead_at: f32,
    first_at: f32,
    engine_at: f32,
    pub scroll: f32,
    pub limit: f32,
}

impl<'a> Pane<'a> {
    fn new(wb: &'a Workbook, sheet: SheetId, axis: Axis, view: u32, frozen: u32, raw: f32) -> Self {
        let lead = if frozen > 0 { view } else { 0 };
        let mut pane = Pane { wb, sheet, axis, lead, first: lead + frozen, lead_at: 0., first_at: 0., engine_at: 0., scroll: 0., limit: f32::INFINITY };
        (pane.lead_at, pane.first_at, pane.engine_at) = (pane.edge(lead), pane.edge(lead + frozen), pane.edge(frozen));
        pane.scroll = pane.round(raw, Round::Nearest);
        pane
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
        let snapped = match how {
            Round::Nearest if target - below <= above - target => below,
            Round::Up if below >= target => below,
            _ => above,
        };
        snapped - self.first_at
    }

    fn bounded(mut self, room: f32, content: f32, reach: u32) -> Self {
        let end = content.max(self.edge(reach + 1));
        self.limit = self.round(end - self.first_at + self.frozen_extent() - room, Round::Up);
        self
    }

    pub fn frozen_extent(&self) -> f32 {
        self.first_at - self.lead_at
    }

    pub fn on_screen(&self, index: u32, at: f32) -> f32 {
        if index < self.first { at - self.lead_at } else { at - self.first_at + self.frozen_extent() - self.scroll }
    }

    pub fn revealed(&self, index: u32, start: f32, size: f32, room: f32) -> f32 {
        if index < self.first {
            return self.scroll;
        }
        let at = start - self.first_at;
        let room = room - self.frozen_extent();
        if at < self.scroll {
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
            return vec![Piece { view: self.scroll, shift: 0., from: 0., to: f32::INFINITY, tracks: (0, end) }];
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
        let composite = across.len() > 1 || down.len() > 1;
        let (mut col_tracks, mut row_tracks, mut single) = (Vec::new(), Vec::new(), None);
        for (ri, r) in down.iter().enumerate() {
            for (ci, c) in across.iter().enumerate() {
                let viewport = Viewport { x: c.view, y: r.view, width: c.to.min(width) - c.shift, height: r.to.min(height) - r.shift };
                let mut list = self.cols.wb.display_list_for(self.cols.sheet, &viewport).ok()?;
                if zoom != 1. {
                    list = xlsx_render::scaled(list, zoom);
                }
                if composite {
                    let grid = list.grid.clone();
                    list.commands.retain(|cmd| !engine_divider(cmd, &grid));
                }
                let clip = Rect::new(HEAD_W + c.from * zoom, HEAD_H + r.from * zoom, (c.to.min(width) - c.from) * zoom, (r.to.min(height) - r.from) * zoom);
                paint(canvas, texts, &list.commands, (HEAD_W + c.shift * zoom, HEAD_H + r.shift * zoom), clip);
                self.mark(canvas, c, r, clip, zoom, marks);
                if ri == 0 {
                    col_tracks.extend(visible(columns(&list.grid), c, zoom));
                }
                if ci == 0 {
                    row_tracks.extend(visible(rows(&list.grid), r, zoom));
                }
                single = Some(list.grid);
            }
        }
        if !composite {
            return single;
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
            cols: Pane::new(&doc.wb, sheet, Axis::Cols, view.col, info.frozen_cols, x).bounded(room_x / zoom, info.content_width, reach(s.cell.1, s.extent.1, LAST_COL)),
            rows: Pane::new(&doc.wb, sheet, Axis::Rows, view.row, info.frozen_rows, y).bounded(room_y / zoom, info.content_height, reach(s.cell.0, s.extent.0, LAST_ROW)),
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
                let sheet = self.sheet_id();
                let info = doc.wb.sheet_info_for(sheet).ok()?;
                let view = self.sheet_view(doc);
                let at = doc.wb.model().sheets.get(sheet.0 as usize)?.freeze_pane.map_or(view, |pane| pane.top_left);
                let cell = doc.wb.cell_rect(sheet, at).ok()?;
                let cols = Pane::new(&doc.wb, sheet, Axis::Cols, view.col, info.frozen_cols, 0.);
                let rows = Pane::new(&doc.wb, sheet, Axis::Rows, view.row, info.frozen_rows, 0.);
                Some(((cell.x - cols.first_at).max(0.), (cell.y - rows.first_at).max(0.)))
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
}
