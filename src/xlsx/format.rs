use betteroffice_xlsx::{
    BorderPatch, BorderPreset, CellRange, CellRef, HorizontalAlignment, NumberFormatMutation, RunUnderline, SelectionFormatting, StylePatch,
    StyleProperty, Workbook,
};

use crate::app::{App, options};

pub(crate) const MAX_FORMAT_CELLS: u64 = 100_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formatting {
    pub shared: SelectionFormatting,
    pub underline: bool,
    pub horizontal: Option<HorizontalAlignment>,
    pub merged: bool,
}

pub(crate) fn cell_count(range: CellRange) -> u64 {
    u64::from(range.end.row - range.start.row + 1) * u64::from(range.end.col - range.start.col + 1)
}

pub(crate) fn bounded(wb: &Workbook, sheet: betteroffice_xlsx::SheetId, range: CellRange) -> CellRange {
    if cell_count(range) <= MAX_FORMAT_CELLS {
        return range;
    }
    let used = wb.sheet(sheet).ok().and_then(|s| s.used_range());
    let end_row = used.map_or(range.start.row, |u| u.end.row).clamp(range.start.row, range.end.row);
    let end_col = used.map_or(range.start.col, |u| u.end.col).clamp(range.start.col, range.end.col);
    CellRange::new(range.start, CellRef::new(end_row, end_col))
}

impl App {
    pub(crate) fn selected_range(&self) -> CellRange {
        let s = self.selection.get();
        let (r0, r1) = s.rows();
        let (c0, c1) = s.cols();
        CellRange::new(CellRef::new(r0, c0), CellRef::new(r1, c1))
    }

    pub fn formatting(&self) -> Formatting {
        let doc = self.doc.borrow();
        let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return Formatting::default() };
        let sheet = self.sheet_id();
        let range = bounded(wb, sheet, self.selected_range());
        let shared = wb.selection_formatting(sheet, range).unwrap_or_default();
        let formats = wb.capture_format(sheet, range).map(|c| c.formats).unwrap_or_default();
        let aligned = !formats.is_empty() && formats.iter().all(|f| f.alignment.h.is_some());
        Formatting {
            horizontal: shared.horizontal_alignment.filter(|_| aligned),
            merged: !wb.merged_ranges(sheet, range).unwrap_or_default().is_empty(),
            underline: !formats.is_empty() && formats.iter().all(|f| f.font.underline != RunUnderline::None),
            shared,
        }
    }

    pub fn patch_style(&self, patch: StylePatch) {
        let range = self.selected_range();
        self.mutate("Couldn't format those cells", |wb, sheet| {
            let range = bounded(wb, sheet, range);
            wb.patch_range_style(sheet, range, patch, options())
        });
        self.focus_grid();
    }

    pub fn set_number_format(&self, format: NumberFormatMutation) {
        let range = self.selected_range();
        self.mutate("Couldn't format those cells", |wb, sheet| {
            let range = bounded(wb, sheet, range);
            wb.set_range_number_format(sheet, range, format, options())
        });
        self.focus_grid();
    }

    pub fn toggle_underline(&self) {
        let on = !self.formatting().underline;
        let range = self.selected_range();
        self.mutate("Couldn't format those cells", |wb, sheet| {
            let range = bounded(wb, sheet, range);
            let mut captured = wb.capture_format(sheet, range)?;
            for format in &mut captured.formats {
                format.font.underline = if on { RunUnderline::Single } else { RunUnderline::None };
            }
            wb.apply_format(sheet, range, captured, options())
        });
        self.focus_grid();
    }

    pub fn toggle(&self, property: StyleProperty) {
        let now = self.formatting();
        let on = |value: Option<bool>| value != Some(true);
        let patch = match property {
            StyleProperty::Bold => StylePatch { bold: Some(on(now.shared.bold)), ..Default::default() },
            StyleProperty::Italic => StylePatch { italic: Some(on(now.shared.italic)), ..Default::default() },
            StyleProperty::Strikethrough => StylePatch { strikethrough: Some(on(now.shared.strikethrough)), ..Default::default() },
            _ => return,
        };
        self.patch_style(patch);
    }

    pub fn set_borders(&self, preset: BorderPreset) {
        self.patch_style(StylePatch { border: Some(BorderPatch { preset: Some(preset), ..Default::default() }), ..Default::default() });
    }

    pub fn set_text_color(&self, color: Option<&str>) {
        self.patch_style(match color {
            Some(c) => StylePatch { text_color: Some(c.into()), ..Default::default() },
            None => StylePatch { clear: vec![StyleProperty::TextColor], ..Default::default() },
        });
    }

    pub fn set_fill_color(&self, color: Option<&str>) {
        self.patch_style(match color {
            Some(c) => StylePatch { fill_color: Some(c.into()), ..Default::default() },
            None => StylePatch { clear: vec![StyleProperty::FillColor], ..Default::default() },
        });
    }
}
