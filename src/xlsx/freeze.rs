use betteroffice_xlsx::{CellRef, FreezePane, Op};

use crate::app::{App, options};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Freeze {
    Selection,
    TopRow,
    FirstColumn,
    Off,
}

impl App {
    pub fn frozen(&self) -> bool {
        let doc = self.doc.borrow();
        let info = doc.as_ref().and_then(|d| d.wb.sheet_info_for(self.sheet_id()).ok());
        info.is_some_and(|i| i.frozen_rows > 0 || i.frozen_cols > 0)
    }

    pub fn freeze(&self, how: Freeze) {
        let (row, col) = self.selection.get().cell;
        let (rows, cols) = match how {
            Freeze::Selection => (row, col),
            Freeze::TopRow => (1, 0),
            Freeze::FirstColumn => (0, 1),
            Freeze::Off => (0, 0),
        };
        let pane = (rows > 0 || cols > 0).then(|| FreezePane::new(rows, cols, CellRef::new(rows, cols)));
        if self.mutate("Couldn't freeze panes", |wb, sheet| wb.apply_ops(vec![Op::SetFreezePane { sheet, pane }], options())) {
            self.scroll.set((0., 0.));
        }
        self.focus_grid();
    }
}
