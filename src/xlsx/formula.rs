use std::ops::Range;
use std::sync::OnceLock;

use betteroffice_xlsx::{MAX_COLS, MAX_ROWS};
use xlsx_calc::{TokKind, Token, lex};

pub struct Function {
    pub name: &'static str,
    pub args: &'static str,
    pub about: &'static str,
}

pub fn functions() -> &'static [Function] {
    static TABLE: OnceLock<Vec<Function>> = OnceLock::new();
    TABLE.get_or_init(|| {
        include_str!("../../assets/functions.tsv")
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                Some(Function { name: fields.next()?, args: fields.next()?, about: fields.next()? })
            })
            .collect()
    })
}

pub fn function(name: &str) -> Option<&'static Function> {
    let name = name.strip_prefix("_xlfn.").unwrap_or(name);
    functions().iter().find(|f| f.name.eq_ignore_ascii_case(name))
}

pub fn starting_with(prefix: &str) -> Vec<&'static Function> {
    let prefix = prefix.to_ascii_uppercase();
    functions().iter().filter(|f| f.name.starts_with(&prefix)).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub span: Range<usize>,
    pub sheet: Option<String>,
    pub start: (u32, u32),
    pub end: (u32, u32),
    pub color: usize,
}

pub fn is_formula(text: &str) -> bool {
    text.starts_with(['=', '+', '-'])
}

fn body(text: &str) -> (usize, &str) {
    match text.strip_prefix('=') {
        Some(rest) => (1, rest),
        None => (0, text),
    }
}

fn tokens(source: &str) -> Option<Vec<Token>> {
    lex(source).ok().or_else(|| (source.matches('"').count() % 2 == 1).then(|| lex(&format!("{source}\"")).ok()).flatten())
}

pub fn references(text: &str) -> Vec<Reference> {
    if !is_formula(text) {
        return Vec::new();
    }
    let (offset, source) = body(text);
    let Some(tokens) = tokens(source) else { return Vec::new() };
    let mut seen: Vec<String> = Vec::new();
    tokens
        .into_iter()
        .filter_map(|token| {
            let (sheet, start, end) = match token.kind {
                TokKind::Ref { sheet, cell } => (sheet, (cell.row, cell.col), (cell.row, cell.col)),
                TokKind::Range { sheet, range } => (sheet, (range.start.row, range.start.col), (range.end.row, range.end.col)),
                TokKind::ColumnRange { sheet, range } => (sheet, (0, range.start), (MAX_ROWS - 1, range.end)),
                TokKind::RowRange { sheet, range } => (sheet, (range.start, 0), (range.end, MAX_COLS - 1)),
                _ => return None,
            };
            let span = offset + token.start..offset + token.end;
            let key = text.get(span.clone())?.replace('$', "").to_uppercase();
            let color = seen.iter().position(|k| *k == key).unwrap_or_else(|| {
                seen.push(key);
                seen.len() - 1
            });
            Some(Reference { span, sheet, start, end, color })
        })
        .collect()
}

fn in_string(text: &str) -> bool {
    text.matches('"').count() % 2 == 1
}

pub fn insertable(text: &str, caret: usize) -> bool {
    let Some(before) = text.get(..caret) else { return false };
    is_formula(text) && !in_string(before) && before.trim_end().ends_with(['=', '(', ',', '+', '-', '*', '/', '^', '&', '<', '>', ':', ';', '{'])
}

pub fn reference_at(text: &str, caret: usize) -> Option<Range<usize>> {
    references(text).into_iter().map(|r| r.span).find(|span| span.start <= caret && caret <= span.end)
}

pub fn cycle_absolute(reference: &str) -> String {
    let (sheet, cells) = match reference.rfind('!') {
        Some(bang) => reference.split_at(bang + 1),
        None => ("", reference),
    };
    let split = |part: &str| {
        let digits = part.find(|c: char| c.is_ascii_digit()).unwrap_or(part.len());
        let col = part[..digits].replace('$', "");
        let row = part[digits..].to_string();
        let col_abs = !col.is_empty() && part.starts_with('$');
        let row_abs = !row.is_empty() && part[..digits].ends_with('$');
        (col, row, col_abs, row_abs)
    };
    let parts: Vec<_> = cells.split(':').map(split).collect();
    let (col_abs, row_abs) = match parts.first().map(|p| (p.2, p.3)).unwrap_or_default() {
        (false, false) => (true, true),
        (true, true) => (false, true),
        (false, true) => (true, false),
        (true, false) => (false, false),
    };
    let mark = |on: bool, s: &str| if on && !s.is_empty() { format!("${s}") } else { s.to_string() };
    let cells: Vec<String> = parts.iter().map(|(col, row, _, _)| format!("{}{}", mark(col_abs, col), mark(row_abs, row))).collect();
    format!("{sheet}{}", cells.join(":"))
}

pub fn call_at(text: &str, caret: usize) -> Option<(&'static Function, usize)> {
    if !is_formula(text) {
        return None;
    }
    let (offset, _) = body(text);
    let before = text.get(offset..caret.max(offset))?;
    let tokens = tokens(before)?;
    let mut calls: Vec<Option<(String, usize)>> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokKind::LParen => {
                let name = index.checked_sub(1).and_then(|i| match &tokens[i].kind {
                    TokKind::Ident(name) => Some(name.clone()),
                    _ => None,
                });
                calls.push(name.map(|name| (name, 0)));
            }
            TokKind::LBrace => calls.push(None),
            TokKind::RParen | TokKind::RBrace => {
                calls.pop();
            }
            TokKind::Comma => {
                if let Some(Some((_, argument))) = calls.last_mut() {
                    *argument += 1;
                }
            }
            _ => {}
        }
    }
    let (name, argument) = calls.into_iter().rev().flatten().next()?;
    Some((function(&name)?, argument))
}

pub fn typed_name(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = text.get(..caret)?;
    if !is_formula(text) || in_string(before) {
        return None;
    }
    let start = before.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).map_or(0, |i| i + 1);
    let name = &before[start..];
    let opener = before[..start].chars().next_back();
    let fits = name.starts_with(|c: char| c.is_ascii_alphabetic()) && !matches!(opener, None | Some('$' | '!' | ':' | '\'' | ']'));
    let called = text[caret..].starts_with('(');
    (fits && !called).then_some(start..caret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_each_distinct_reference_in_order() {
        let found: Vec<_> = references("=SUM(A1:B2)+Rates!$C$3*a1+$A$1").into_iter().map(|r| (r.span, r.sheet, r.start, r.end, r.color)).collect();
        assert_eq!(
            found,
            vec![
                (5..10, None, (0, 0), (1, 1), 0),
                (12..22, Some("Rates".into()), (2, 2), (2, 2), 1),
                (23..25, None, (0, 0), (0, 0), 2),
                (26..30, None, (0, 0), (0, 0), 2),
            ]
        );
        assert!(references("A1+B1").is_empty());
    }

    #[test]
    fn f4_cycles_through_absolute_and_mixed_references() {
        let mut seen = vec!["A1".to_string()];
        for _ in 0..4 {
            seen.push(cycle_absolute(seen.last().unwrap()));
        }
        assert_eq!(seen, ["A1", "$A$1", "A$1", "$A1", "A1"]);
        assert_eq!(cycle_absolute("Rates!B2:C3"), "Rates!$B$2:$C$3");
        assert_eq!(cycle_absolute("A:B"), "$A:$B");
        assert_eq!(cycle_absolute("$A:$B"), "A:B");
        assert_eq!(cycle_absolute("1:3"), "$1:$3");
        assert_eq!(cycle_absolute("$1:$3"), "1:3");
    }

    #[test]
    fn finds_the_argument_being_typed() {
        let at = |text: &str| call_at(text, text.len()).map(|(f, argument)| (f.name, argument));
        assert_eq!(at("=IF(A1>0,SUM(B1,"), Some(("SUM", 1)));
        assert_eq!(at("=IF(A1>0,SUM(B1),"), Some(("IF", 2)));
        assert_eq!(at("=IF(A1=\"a,b"), Some(("IF", 0)));
        assert_eq!(at("=_xlfn.XLOOKUP(A1,"), Some(("XLOOKUP", 1)));
        assert_eq!(at("=A1+"), None);
    }

    #[test]
    fn knows_where_a_reference_can_go() {
        assert!(insertable("=SUM(", 5));
        assert!(insertable("=A1+ ", 5));
        assert!(insertable("-", 1));
        assert!(!insertable("=A1", 3));
        assert!(!insertable("=\"a,", 4));
        assert!(!insertable("hello,", 6));
    }

    #[test]
    fn suggests_functions_for_the_name_being_typed() {
        assert_eq!(typed_name("=1+su", 5), Some(3..5));
        assert_eq!(typed_name("=Rates!A", 8), None);
        assert_eq!(typed_name("=\"su", 4), None);
        assert!(starting_with("vlo").iter().any(|f| f.name == "VLOOKUP"));
    }

    #[test]
    fn offers_only_functions_betteroffice_calculates() {
        let unknown: Vec<_> = functions().iter().filter(|f| xlsx_calc::functions::may_call_uncomputable(&format!("{}()", f.name))).map(|f| f.name).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert!(["SUM", "VLOOKUP", "XLOOKUP", "TEXTJOIN"].iter().all(|name| function(name).is_some()));
    }
}
