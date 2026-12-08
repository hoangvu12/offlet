use betteroffice_xlsx::Op;

use super::grid::{LAST_COL, LAST_ROW};
use crate::app::{App, Selection, options};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    Rows,
    Cols,
}

impl App {
    pub fn whole_axis(&self) -> Option<Axis> {
        let s = self.selection.get();
        match (s.rows(), s.cols()) {
            ((0, LAST_ROW), _) => Some(Axis::Cols),
            (_, (0, LAST_COL)) => Some(Axis::Rows),
            _ => None,
        }
    }

    pub fn span(&self, axis: Axis) -> (u32, u32) {
        let s = self.selection.get();
        let (start, end) = if axis == Axis::Rows { s.rows() } else { s.cols() };
        (start, end - start + 1)
    }

    fn select_band(&self, axis: Axis, start: u32, count: u32) {
        let last = start + count - 1;
        self.selection.set(match axis {
            Axis::Rows => Selection { cell: (start, 0), extent: (last.min(LAST_ROW), LAST_COL) },
            Axis::Cols => Selection { cell: (0, start), extent: (LAST_ROW, last.min(LAST_COL)) },
        });
        self.load_input();
    }

    pub fn insert(&self, axis: Axis, after: bool) {
        let (start, count) = self.span(axis);
        let at = if after { start + count } else { start };
        let done = self.mutate("Couldn't insert", |wb, sheet| {
            let op = match axis {
                Axis::Rows => Op::InsertRows { sheet, at, count },
                Axis::Cols => Op::InsertCols { sheet, at, count },
            };
            wb.apply_ops(vec![op], options())
        });
        if done {
            self.select_band(axis, at, count);
        }
    }

    pub fn delete(&self, axis: Axis) {
        let (at, count) = self.span(axis);
        let done = self.mutate("Couldn't delete", |wb, sheet| {
            let op = match axis {
                Axis::Rows => Op::DeleteRows { sheet, at, count },
                Axis::Cols => Op::DeleteCols { sheet, at, count },
            };
            wb.apply_ops(vec![op], options())
        });
        if done {
            self.select_band(axis, at, 1);
        }
    }
}

pub fn count_label(count: u32, one: &str, many: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {many}") }
}
