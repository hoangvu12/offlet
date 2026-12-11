use std::cell::Cell as Flag;

use betteroffice_xlsx::{Cell, CellRef, CellValue, Sheet, Workbook, WorkbookModel};
use encoding_rs::WINDOWS_1252;

const BOM: &[u8] = b"\xEF\xBB\xBF";
const SNIFFED_LINES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Encoding {
    Utf8 { bom: bool },
    Windows1252,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dialect {
    pub delimiter: u8,
    pub encoding: Encoding,
    pub crlf: bool,
    pub final_newline: bool,
    pub columns: u32,
}

pub struct CsvFile {
    pub dialect: Dialect,
    pub warned: Flag<bool>,
}

pub fn read(bytes: &[u8], tab_by_default: bool) -> Result<(Workbook, Dialect), String> {
    let (text, encoding) = decode(bytes);
    let delimiter = sniff_delimiter(&text).unwrap_or(if tab_by_default { b'\t' } else { b',' });
    let mut reader = ::csv::ReaderBuilder::new().delimiter(delimiter).has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut sheet = Sheet::new("Sheet1");
    let mut record = ::csv::StringRecord::new();
    let (mut row, mut columns) = (0, 0);
    while reader.read_record(&mut record).map_err(|e| e.to_string())? {
        columns = columns.max(record.len() as u32);
        for (col, field) in record.iter().enumerate() {
            if !field.is_empty() {
                sheet.set_cell(CellRef::new(row, col as u32), Cell { value: value_of(field), ..Cell::default() });
            }
        }
        row += 1;
    }
    let model = WorkbookModel { sheets: vec![sheet], ..WorkbookModel::default() };
    let wb = open_as_package(&model)?;
    let line_end = text.find('\n');
    let dialect = Dialect {
        delimiter,
        encoding,
        crlf: line_end.is_none_or(|at| text[..at].ends_with('\r')),
        final_newline: text.is_empty() || text.ends_with('\n'),
        columns,
    };
    Ok((wb, dialect))
}

// Workbook::from_model builds BetterOffice's edit authority for every cell up front
// (~6 s for 1M cells); Workbook::open defers it, so the model goes through a package.
fn open_as_package(model: &WorkbookModel) -> Result<Workbook, String> {
    let parts = xlsx_parse::serialize_workbook(model).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in parts {
        zip.start_file(name, stored).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut zip, &bytes).map_err(|e| e.to_string())?;
    }
    let package = zip.finish().map_err(|e| e.to_string())?.into_inner();
    Workbook::open(&package).map_err(|e| e.to_string())
}

fn decode(bytes: &[u8]) -> (String, Encoding) {
    let (bom, body) = match bytes.strip_prefix(BOM) {
        Some(body) => (true, body),
        None => (false, bytes),
    };
    match std::str::from_utf8(body) {
        Ok(text) => (text.to_owned(), Encoding::Utf8 { bom }),
        Err(_) => (WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(), Encoding::Windows1252),
    }
}

fn sniff_delimiter(text: &str) -> Option<u8> {
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).take(SNIFFED_LINES).collect();
    [b',', b';', b'\t']
        .into_iter()
        .map(|delimiter| (delimiter, lines.iter().map(|line| count_outside_quotes(line, delimiter)).min().unwrap_or(0)))
        .filter(|&(_, least)| least > 0)
        .max_by_key(|&(delimiter, least)| (least, delimiter == b','))
        .map(|(delimiter, _)| delimiter)
}

fn count_outside_quotes(line: &str, delimiter: u8) -> usize {
    let mut quoted = false;
    line.bytes()
        .filter(|&byte| {
            if byte == b'"' {
                quoted = !quoted;
            }
            byte == delimiter && !quoted
        })
        .count()
}

fn value_of(field: &str) -> CellValue {
    match field.parse::<f64>() {
        Ok(number) if number.is_finite() && number.to_string() == field => CellValue::Number { value: number },
        _ => CellValue::Text { value: field.to_owned() },
    }
}

pub struct Saved {
    pub bytes: Vec<u8>,
    pub lost: Vec<&'static str>,
}

pub fn write(model: &WorkbookModel, dialect: Dialect) -> Result<Saved, String> {
    let mut lost = Vec::new();
    if model.sheets.len() > 1 {
        lost.push("other sheets");
    }
    let Some(sheet) = model.sheets.first() else { return Err("the workbook has no sheets".into()) };
    if !sheet.merges.is_empty() || sheet.iter_cells().any(|(_, cell)| cell.style.is_some()) {
        lost.push("formatting");
    }
    if sheet.iter_cells().any(|(_, cell)| cell.formula.is_some()) {
        lost.push("formulas, which keep only their results");
    }

    let columns = sheet.iter_cells().map(|(at, _)| at.col + 1).max().unwrap_or(0).max(dialect.columns) as usize;
    let terminator = if dialect.crlf { ::csv::Terminator::CRLF } else { ::csv::Terminator::Any(b'\n') };
    let mut writer = ::csv::WriterBuilder::new().delimiter(dialect.delimiter).terminator(terminator).from_writer(Vec::new());
    let mut fields = vec![String::new(); columns];
    let mut row = 0;
    let mut cells = sheet.iter_cells().peekable();
    while let Some(&(at, _)) = cells.peek() {
        while row < at.row {
            writer.write_record(vec![""; columns]).map_err(|e| e.to_string())?;
            row += 1;
        }
        fields.iter_mut().for_each(String::clear);
        while let Some((at, cell)) = cells.next_if(|(at, _)| at.row == row) {
            fields[at.col as usize] = text_of(model, cell);
        }
        writer.write_record(&fields).map_err(|e| e.to_string())?;
        row += 1;
    }
    let mut bytes = writer.into_inner().map_err(|e| e.to_string())?;
    if !dialect.final_newline {
        let end = if dialect.crlf { 2 } else { 1 };
        bytes.truncate(bytes.len().saturating_sub(end));
    }

    let bytes = match dialect.encoding {
        Encoding::Utf8 { bom: true } => [BOM, &bytes].concat(),
        Encoding::Utf8 { bom: false } => bytes,
        Encoding::Windows1252 => {
            let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            let (encoded, _, unmappable) = WINDOWS_1252.encode(&text);
            if unmappable {
                lost.push("characters Windows-1252 can't hold");
            }
            encoded.into_owned()
        }
    };
    Ok(Saved { bytes, lost })
}

fn text_of(model: &WorkbookModel, cell: &Cell) -> String {
    match &cell.value {
        CellValue::Number { value } if cell.style.is_none() => value.to_string(),
        CellValue::Text { value } => value.clone(),
        _ => xlsx_render::display_text(&model.styles, model.date_system, cell),
    }
}

#[cfg(test)]
mod tests {
    use betteroffice_xlsx::{CellRef, SheetId};

    use super::*;
    use crate::app::options;

    fn open(bytes: &[u8]) -> (Workbook, Dialect) {
        read(bytes, false).unwrap()
    }

    fn input(wb: &Workbook, row: u32, col: u32) -> String {
        wb.cell(SheetId(0), CellRef::new(row, col)).unwrap().input
    }

    fn save(wb: &Workbook, dialect: Dialect) -> Vec<u8> {
        write(wb.model(), dialect).unwrap().bytes
    }

    fn edit(wb: &mut Workbook, row: u32, col: u32, text: &str) {
        assert!(wb.edit_cell(SheetId(0), CellRef::new(row, col), text, options()).unwrap().applied);
    }

    #[test]
    fn unedited_files_save_back_byte_for_byte() {
        let files: [&[u8]; 9] = [
            b"name,note\r\n\"Smith, J\",\"said \"\"hi\"\"\"\r\n\"two\nlines\",x\r\n",
            b"a;b;c\n1,5;2;3\n",
            b"a\tb\tc\n1\t2\t3\n",
            b"\xEF\xBB\xBFid,city\r\n1,M\xC3\xBCnchen\r\n",
            b"id,city\n1,M\xC3\xBCnchen\n",
            b"id,city\r\n1,M\xFCnchen\r\n",
            b"id,amount\n00123,1.50\n12345678901234567890,-0.25\n",
            b"a,b,,\nc,,,\n",
            b"a,b\n1,2",
        ];
        for bytes in files {
            let (wb, dialect) = open(bytes);
            assert_eq!(String::from_utf8_lossy(&save(&wb, dialect)), String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn quoted_fields_keep_commas_quotes_and_newlines() {
        let (wb, _) = open(b"\"Smith, J\",\"said \"\"hi\"\"\",\"two\r\nlines\"\r\n");
        assert_eq!(input(&wb, 0, 0), "Smith, J");
        assert_eq!(input(&wb, 0, 1), "said \"hi\"");
        assert_eq!(input(&wb, 0, 2), "two\r\nlines");
    }

    #[test]
    fn delimiter_is_detected_from_the_first_lines() {
        let (wb, dialect) = open(b"name;price\nTea, green;1,5\n");
        assert_eq!(dialect.delimiter, b';');
        assert_eq!(input(&wb, 1, 0), "Tea, green");
        assert_eq!(input(&wb, 1, 1), "1,5");
        assert_eq!(open(b"a\tb\n1\t2\n").1.delimiter, b'\t');
        assert_eq!(open(b"\"x;y\",b\n").1.delimiter, b',');
        assert_eq!(read(b"one\ntwo\n", true).unwrap().1.delimiter, b'\t');
    }

    #[test]
    fn windows_1252_bytes_read_as_their_characters() {
        let (wb, dialect) = open(b"caf\xE9,\x80 5\n");
        assert_eq!(dialect.encoding, Encoding::Windows1252);
        assert_eq!(input(&wb, 0, 0), "café");
        assert_eq!(input(&wb, 0, 1), "€ 5");
    }

    #[test]
    fn numbers_become_numbers_only_when_no_digit_is_lost() {
        let (wb, _) = open(b"42,-3.5,00123,12345678901234567890,1.50,1e3, 7\n");
        let number = |col| matches!(wb.model().sheets[0].cell(CellRef::new(0, col)).unwrap().value, CellValue::Number { .. });
        assert_eq!((0..7).map(number).collect::<Vec<_>>(), [true, true, false, false, false, false, false]);
        let text = |col| wb.model().sheets[0].cell(CellRef::new(0, col)).unwrap().value.clone();
        assert_eq!(text(2), CellValue::Text { value: "00123".into() });
        assert_eq!(text(3), CellValue::Text { value: "12345678901234567890".into() });
    }

    #[test]
    fn edits_save_in_the_files_own_dialect() {
        let (mut wb, dialect) = open(b"\xEF\xBB\xBFid;note\r\n00123;\"a;b\"\r\n");
        edit(&mut wb, 1, 1, "x \"y\"");
        edit(&mut wb, 2, 0, "7");
        let saved = write(wb.model(), dialect).unwrap();
        assert_eq!(saved.bytes, b"\xEF\xBB\xBFid;note\r\n00123;\"x \"\"y\"\"\"\r\n7;\r\n");
        assert!(saved.lost.is_empty());
        let (back, _) = open(&saved.bytes);
        assert_eq!(input(&back, 1, 1), "x \"y\"");
    }

    #[test]
    fn formulas_save_their_results_and_say_so() {
        let (mut wb, dialect) = open(b"2,3\n");
        edit(&mut wb, 0, 2, "=A1*B1");
        let saved = write(wb.model(), dialect).unwrap();
        assert_eq!(saved.bytes, b"2,3,6\n");
        assert_eq!(saved.lost, ["formulas, which keep only their results"]);
    }

    #[test]
    fn windows_1252_files_save_as_windows_1252() {
        let (mut wb, dialect) = open(b"caf\xE9\r\n");
        edit(&mut wb, 0, 1, "na\u{EF}ve");
        assert_eq!(save(&wb, dialect), b"caf\xE9,na\xEFve\r\n");
        edit(&mut wb, 0, 1, "\u{4E2D}");
        assert_eq!(write(wb.model(), dialect).unwrap().lost, ["characters Windows-1252 can't hold"]);
    }
}
