use betteroffice_xlsx::{CellRange, CellRef, CellValue, GridMeta, Op, SheetId, Workbook};
use xlsx_render::wrap::estimate_text_width;

use super::clipboard::shown;
use super::format::bounded;
use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W, Track, columns, rows};
use super::grid::{LAST_COL, LAST_ROW};
use super::structure::Axis;
use crate::app::{App, options};

const GRIP: f32 = 4.;
const MIN_SIZE: f32 = 2.;
const FIT_PADDING: f32 = 9.;
const DIGIT_PX: f64 = 7.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub axis: Axis,
    pub index: u32,
    pub end: f32,
    pub size: f32,
}

impl Edge {
    pub fn dragged(self, by: f32) -> Self {
        let size = (self.size + by).max(MIN_SIZE);
        Self { end: self.end - self.size + size, size, ..self }
    }
}

fn nearest(tracks: impl Iterator<Item = Track>, at: f32) -> Option<Track> {
    let gap = |t: &Track| (t.start + t.size - at).abs();
    tracks.filter(|t| t.size > 0. && gap(t) <= GRIP).min_by(|a, b| gap(a).total_cmp(&gap(b)))
}

pub fn edge_at(grid: &GridMeta, x: f32, y: f32) -> Option<Edge> {
    if y < HEAD_H && x >= HEAD_W {
        let t = nearest(columns(grid), x - HEAD_W)?;
        return Some(Edge { axis: Axis::Cols, index: t.index, end: HEAD_W + t.start + t.size, size: t.size });
    }
    if x < HEAD_W && y >= HEAD_H {
        let t = nearest(rows(grid), y - HEAD_H)?;
        return Some(Edge { axis: Axis::Rows, index: t.index, end: HEAD_H + t.start + t.size, size: t.size });
    }
    None
}

fn fit_column(wb: &Workbook, sheet: SheetId, col: u32) -> Option<f64> {
    let cells = wb.sheet(sheet).ok()?;
    let used = cells.used_range()?;
    let range = bounded(wb, sheet, CellRange::new(CellRef::new(used.start.row, col), CellRef::new(used.end.row, col)));
    let captured = wb.capture_format(sheet, range).ok()?;
    let merges = wb.merged_ranges(sheet, range).unwrap_or_default();
    let widest = (range.start.row..=range.end.row)
        .zip(&captured.formats)
        .filter(|(row, _)| !merges.iter().any(|m| m.contains(CellRef::new(*row, col))))
        .filter_map(|(row, format)| {
            let value = &cells.cell(CellRef::new(row, col))?.value;
            if matches!(value, CellValue::Empty) {
                return None;
            }
            let size = format.font.size_pt.unwrap_or(11.);
            shown(wb, value, format)
                .lines()
                .map(|line| estimate_text_width(line, size))
                .reduce(f32::max)
        })
        .reduce(f32::max)?;
    Some(column_width(widest + FIT_PADDING))
}

fn column_width(px: f32) -> f64 {
    (f64::from(px) / DIGIT_PX * 256.).round() / 256.
}

fn row_height(px: f32) -> f64 {
    (f64::from(px) * 3.).round() / 4.
}

impl App {
    fn resized(&self, axis: Axis, index: u32) -> Vec<u32> {
        let s = self.selection.get();
        let (band, across, last) = match axis {
            Axis::Cols => (s.cols(), s.rows(), LAST_ROW),
            Axis::Rows => (s.rows(), s.cols(), LAST_COL),
        };
        if across != (0, last) || !(band.0..=band.1).contains(&index) {
            return vec![index];
        }
        let used_end = {
            let doc = self.doc.borrow();
            let used = doc.as_ref().and_then(|d| d.wb.sheet(self.sheet_id()).ok()?.used_range());
            used.map_or(0, |u| if axis == Axis::Cols { u.end.col } else { u.end.row })
        };
        (band.0..=band.1.min(used_end.max(index))).collect()
    }

    pub fn resize(&self, edge: Edge, fit: bool) {
        let zoom = self.zoom.get();
        let targets = self.resized(edge.axis, edge.index);
        self.mutate("Couldn't resize", |wb, sheet| {
            let ops = targets
                .iter()
                .map(|&at| match edge.axis {
                    Axis::Cols => {
                        let width = if fit { fit_column(wb, sheet, at) } else { Some(column_width(edge.size / zoom)) };
                        Op::SetColWidth { sheet, col: at, width }
                    }
                    Axis::Rows => {
                        let height = (!fit).then(|| row_height(edge.size / zoom));
                        Op::SetRowHeight { sheet, row: at, height }
                    }
                })
                .collect();
            wb.apply_ops(ops, options())
        });
    }
}
