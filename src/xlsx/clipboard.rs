use betteroffice_xlsx::{CellInput, CellRange, CellRef, CellState, CellValue, Op, SheetId, Workbook, translate_formula};
use xlsx_model::numfmt::{builtin_format_code, format_value};
use xlsx_model::{BorderEdge, BorderStyle, CellFormat, Color, Fill, HAlign, NumberFormat, RunUnderline, VAlign};

use super::format::bounded;
use super::html::{self, Pasted};
use crate::app::{App, Selection, options};

pub struct Copied {
    origin: CellRef,
    rows: u32,
    cols: u32,
    cells: Vec<CellState>,
    merges: Vec<CellRange>,
    text: String,
}

fn same_text(a: &str, b: &str) -> bool {
    let tidy = |s: &str| s.replace("\r\n", "\n").trim_end_matches('\n').to_string();
    tidy(a) == tidy(b)
}

fn format_code(format: &NumberFormat) -> &str {
    match format {
        NumberFormat::Builtin { id } => builtin_format_code(*id).unwrap_or("General"),
        NumberFormat::Custom { pattern } => pattern,
    }
}

pub(crate) fn shown(wb: &Workbook, value: &CellValue, format: &CellFormat) -> String {
    format_value(value, format_code(&format.number_format), wb.model().date_system).text
}

fn css_color(wb: &Workbook, color: &Color) -> Option<String> {
    wb.model().styles.resolve_color(color)
}

fn css_border(wb: &Workbook, edge: &Option<BorderEdge>) -> String {
    let Some(edge) = edge else { return "none".into() };
    let (width, line) = match edge.style {
        BorderStyle::Medium | BorderStyle::MediumDashed | BorderStyle::MediumDashDot | BorderStyle::MediumDashDotDot => ("1.0pt", "solid"),
        BorderStyle::Thick => ("1.5pt", "solid"),
        BorderStyle::Double => ("2.0pt", "double"),
        BorderStyle::Dotted | BorderStyle::Hair => (".5pt", "dotted"),
        BorderStyle::Dashed | BorderStyle::DashDot | BorderStyle::DashDotDot | BorderStyle::SlantDashDot => (".5pt", "dashed"),
        _ => (".5pt", "solid"),
    };
    let color = edge.color.as_ref().and_then(|c| css_color(wb, c)).unwrap_or_else(|| "#000000".into());
    format!("{width} {line} {color}")
}

fn cell_css(wb: &Workbook, format: &CellFormat) -> String {
    let font = &format.font;
    let mut css = vec![
        format!("font-family:'{}'", font.name.as_deref().unwrap_or("Calibri")),
        format!("font-size:{}pt", font.size_pt.unwrap_or(11.)),
        format!("font-weight:{}", if font.bold { 700 } else { 400 }),
        format!("font-style:{}", if font.italic { "italic" } else { "normal" }),
    ];
    let lines: Vec<&str> = [(font.underline != RunUnderline::None, "underline"), (font.strike, "line-through")]
        .into_iter()
        .filter_map(|(on, line)| on.then_some(line))
        .collect();
    css.push(format!("text-decoration:{}", if lines.is_empty() { "none".into() } else { lines.join(" ") }));
    if let Some(color) = font.color.as_ref().and_then(|c| css_color(wb, c)) {
        css.push(format!("color:{color}"));
    }
    let fill = match &format.fill {
        Fill::Solid(color) | Fill::Pattern { fg: Some(color), .. } => css_color(wb, color),
        _ => None,
    };
    if let Some(fill) = fill {
        css.push(format!("background:{fill}"));
    }
    let align = match format.alignment.h {
        Some(HAlign::Left) => Some("left"),
        Some(HAlign::Center | HAlign::CenterContinuous | HAlign::Distributed) => Some("center"),
        Some(HAlign::Right) => Some("right"),
        Some(HAlign::Justify) => Some("justify"),
        _ => None,
    };
    if let Some(align) = align {
        css.push(format!("text-align:{align}"));
    }
    let valign = match format.alignment.v {
        Some(VAlign::Top) => "top",
        Some(VAlign::Center | VAlign::Justify | VAlign::Distributed) => "middle",
        _ => "bottom",
    };
    css.push(format!("vertical-align:{valign}"));
    css.push(format!("white-space:{}", if format.alignment.wrap_text { "normal" } else { "nowrap" }));
    let border = &format.border;
    for (side, edge) in [("top", &border.top), ("right", &border.right), ("bottom", &border.bottom), ("left", &border.left)] {
        css.push(format!("border-{side}:{}", css_border(wb, edge)));
    }
    let code = format_code(&format.number_format);
    if code != "General" {
        css.push(format!("mso-number-format:\"{}\"", code.replace('\\', "\\\\").replace('"', "\\0022")));
    }
    css.join(";")
}

impl App {
    pub fn copy(&self) {
        let selection = self.selection.get();
        let (r0, r1) = selection.rows();
        let (c0, c1) = selection.cols();
        let doc = self.doc.borrow();
        let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return };
        let sheet = self.sheet_id();
        let range = bounded(wb, sheet, CellRange::new(CellRef::new(r0, c0), CellRef::new(r1, c1)));
        let (Ok(cells), Ok(captured)) = (wb.sheet(sheet), wb.capture_format(sheet, range)) else {
            drop(doc);
            self.notice.set(Some("Couldn't copy: select fewer cells".into()));
            return;
        };
        let (rows, cols) = (range.end.row - range.start.row + 1, range.end.col - range.start.col + 1);
        let merges: Vec<CellRange> = wb
            .merged_ranges(sheet, range)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| range.contains(m.start) && range.contains(m.end))
            .collect();
        let covered = |at: CellRef| merges.iter().any(|m| m.contains(at) && m.start != at);
        let mut states = Vec::with_capacity((rows * cols) as usize);
        let mut text = String::new();
        let mut table = String::from("<table style=\"border-collapse:collapse\">");
        for row in range.start.row..=range.end.row {
            let mut line = Vec::with_capacity(cols as usize);
            table.push_str("<tr>");
            for col in range.start.col..=range.end.col {
                let at = CellRef::new(row, col);
                let index = ((row - range.start.row) * cols + col - range.start.col) as usize;
                let format = &captured.formats[index];
                let cell = cells.cell(at);
                let state = CellState {
                    value: cell.map_or(CellValue::Empty, |c| c.value.clone()),
                    formula: cell.and_then(|c| c.formula.clone()),
                    style: captured.source_styles[index],
                };
                let display = shown(wb, &state.value, format);
                line.push(display.replace(['\t', '\n', '\r'], " "));
                if !covered(at) {
                    let span = merges.iter().find(|m| m.start == at).map_or(String::new(), |m| {
                        format!(" rowspan=\"{}\" colspan=\"{}\"", m.end.row - m.start.row + 1, m.end.col - m.start.col + 1)
                    });
                    let number = match state.value {
                        CellValue::Number { value } => format!(" x:num=\"{value}\""),
                        _ => String::new(),
                    };
                    table.push_str(&format!("<td{span}{number} style=\"{}\">{}</td>", html::escape(&cell_css(wb, format)), html::escape(&display)));
                }
                states.push(state);
            }
            table.push_str("</tr>");
            text.push_str(&line.join("\t"));
            text.push_str("\r\n");
        }
        table.push_str("</table>");
        let origin = range.start;
        drop(doc);
        if let Some(platform) = self.nodes.borrow().platform.clone() {
            platform.0.set_clipboard_rich_text(text.clone(), table);
        }
        if let Some(doc) = self.doc.borrow_mut().as_mut() {
            doc.copied = Some(Copied { origin, rows, cols, cells: states, merges, text });
        }
    }

    pub fn paste(&self) {
        let Some(text) = self.nodes.borrow().platform.clone().and_then(|p| p.0.clipboard_text()) else { return };
        let s = self.selection.get();
        let to = CellRef::new(s.rows().0, s.cols().0);
        let sheet = self.sheet_id();
        let planned = {
            let doc = self.doc.borrow();
            let Some(doc) = doc.as_ref() else { return };
            match doc.copied.as_ref().filter(|c| same_text(&c.text, &text)) {
                Some(copied) => Some(copied_ops(&doc.wb, sheet, to, copied)),
                None => html::clipboard_html().and_then(|h| html::parse(&h)).and_then(|p| html_ops(&doc.wb, sheet, to, p)),
            }
        };
        let pasted = match planned {
            Some((ops, size)) => self.mutate("Couldn't paste", |wb, _| wb.apply_ops(ops, options())).then_some(size),
            None => {
                let edits: Vec<CellInput> = text
                    .trim_end_matches(['\r', '\n'])
                    .split('\n')
                    .enumerate()
                    .flat_map(|(i, line)| {
                        line.trim_end_matches('\r').split('\t').enumerate().map(move |(j, value)| CellInput {
                            cell: CellRef::new(to.row + i as u32, to.col + j as u32),
                            input: value.to_string(),
                        })
                    })
                    .collect();
                let size = edits.iter().fold((1, 1), |(r, c), e| (r.max(e.cell.row - to.row + 1), c.max(e.cell.col - to.col + 1)));
                self.mutate("Couldn't paste", |wb, sheet| wb.edit_cells(sheet, &edits, options())).then_some(size)
            }
        };
        if let Some((rows, cols)) = pasted.filter(|_| s.is_single()) {
            self.selection.set(Selection { cell: (to.row, to.col), extent: (to.row + rows - 1, to.col + cols - 1) });
            self.load_input();
        }
    }
}

fn copied_ops(wb: &Workbook, sheet: SheetId, to: CellRef, copied: &Copied) -> (Vec<Op>, (u32, u32)) {
    let target = CellRange::new(to, CellRef::new(to.row + copied.rows - 1, to.col + copied.cols - 1));
    let mut ops = unmerge(wb, sheet, target);
    for (index, state) in copied.cells.iter().enumerate() {
        let (i, j) = (index as u32 / copied.cols, index as u32 % copied.cols);
        let (from, at) = (CellRef::new(copied.origin.row + i, copied.origin.col + j), CellRef::new(to.row + i, to.col + j));
        let mut cell = state.clone();
        cell.formula = cell.formula.map(|f| translate_formula(&f, from, at).unwrap_or(f));
        ops.push(Op::SetCell { sheet, at, cell });
    }
    ops.extend(copied.merges.iter().map(|m| Op::MergeCells { sheet, range: shift(*m, copied.origin, to) }));
    (ops, (copied.rows, copied.cols))
}

fn shift(range: CellRange, from: CellRef, to: CellRef) -> CellRange {
    let at = |c: CellRef| CellRef::new(c.row - from.row + to.row, c.col - from.col + to.col);
    CellRange::new(at(range.start), at(range.end))
}

fn unmerge(wb: &Workbook, sheet: SheetId, target: CellRange) -> Vec<Op> {
    wb.merged_ranges(sheet, target).unwrap_or_default().into_iter().map(|range| Op::UnmergeCells { sheet, range }).collect()
}

fn html_ops(wb: &Workbook, sheet: SheetId, to: CellRef, pasted: Pasted) -> Option<(Vec<Op>, (u32, u32))> {
    let target = CellRange::new(to, CellRef::new(to.row + pasted.rows - 1, to.col + pasted.cols - 1));
    let mut ops = unmerge(wb, sheet, target);
    let mut captured = wb.capture_format(sheet, target).ok()?;
    for (index, cell) in pasted.cells.into_iter().enumerate() {
        let (i, j) = (index as u32 / pasted.cols, index as u32 % pasted.cols);
        ops.push(Op::SetCell { sheet, at: CellRef::new(to.row + i, to.col + j), cell: CellState { value: cell.value, formula: None, style: None } });
        captured.formats[index] = cell.format;
    }
    captured.kept.clear();
    ops.push(Op::ApplyRangeFormat { sheet, range: target, format: captured });
    ops.extend(pasted.merges.iter().map(|m| Op::MergeCells { sheet, range: shift(*m, CellRef::new(0, 0), to) }));
    Some((ops, (pasted.rows, pasted.cols)))
}
