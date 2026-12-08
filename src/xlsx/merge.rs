use betteroffice_xlsx::{CellRange, CellRef, CellState, CellValue, HorizontalAlignment, Op, SheetId, StylePatch, Workbook};

use super::format::{MAX_FORMAT_CELLS, cell_count};
use crate::app::{App, options};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Merge {
    Centre,
    Across,
    Cells,
}

fn clear_covered(wb: &Workbook, sheet: SheetId, area: CellRange, ops: &mut Vec<Op>) {
    let Ok(cells) = wb.sheet(sheet) else { return };
    for row in area.start.row..=area.end.row {
        for col in area.start.col..=area.end.col {
            let at = CellRef::new(row, col);
            let Some(cell) = cells.cell(at).filter(|_| at != area.start) else { continue };
            if cell.formula.is_some() || !matches!(cell.value, CellValue::Empty) {
                ops.push(Op::SetCell { sheet, at, cell: CellState { value: CellValue::Empty, formula: None, style: cell.style } });
            }
        }
    }
}

impl App {
    pub fn merge(&self, how: Merge) {
        let range = self.selected_range();
        let areas: Vec<CellRange> = match how {
            Merge::Across => (range.start.row..=range.end.row)
                .map(|row| CellRange::new(CellRef::new(row, range.start.col), CellRef::new(row, range.end.col)))
                .collect(),
            Merge::Centre | Merge::Cells => vec![range],
        };
        if areas.iter().all(|a| a.start == a.end) {
            return;
        }
        if cell_count(range) > MAX_FORMAT_CELLS {
            self.notice.set(Some("Couldn't merge: select fewer cells".into()));
            return;
        }
        self.mutate("Couldn't merge", |wb, sheet| {
            let mut ops = Vec::new();
            for &area in &areas {
                clear_covered(wb, sheet, area, &mut ops);
                ops.push(Op::MergeCells { sheet, range: area });
            }
            if how == Merge::Centre {
                let patch = StylePatch { horizontal_alignment: Some(HorizontalAlignment::Center), ..Default::default() };
                ops.push(Op::PatchRangeStyle { sheet, range, patch });
            }
            wb.apply_ops(ops, options())
        });
        self.focus_grid();
    }

    pub fn unmerge(&self) {
        let range = self.selected_range();
        self.mutate("Couldn't unmerge", |wb, sheet| {
            let ops = wb.merged_ranges(sheet, range).unwrap_or_default().into_iter().map(|range| Op::UnmergeCells { sheet, range }).collect();
            wb.apply_ops(ops, options())
        });
        self.focus_grid();
    }
}
