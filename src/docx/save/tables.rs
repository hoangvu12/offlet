use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::ops::Range;
use std::sync::Arc;

use docx_parse::block::BlockContent;
use docx_parse::table::{Table, TableCell, TableRow};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Stories;

const SOURCE_CELL: &str = "_sourceCellStory";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Clone, Deserialize, PartialEq)]
pub struct Layout {
    grid: Vec<f64>,
    rows: Vec<LayoutRow>,
    #[serde(rename = "tblPr", default)]
    properties: Value,
}

#[derive(Clone, Deserialize, PartialEq)]
struct LayoutRow {
    cells: Vec<LayoutCell>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct LayoutCell {
    story: String,
    #[serde(rename = "tcPr", default)]
    properties: Value,
}

impl Layout {
    fn id(&self) -> Option<&str> {
        let story = &self.rows.first()?.cells.first()?.story;
        let table = story.rfind(":r")?;
        Some(&story[..table])
    }

    fn cells(&self) -> impl Iterator<Item = (usize, usize, &LayoutCell)> {
        self.rows.iter().enumerate().flat_map(|(row, cells)| {
            cells
                .cells
                .iter()
                .enumerate()
                .map(move |(column, cell)| (row, column, cell))
        })
    }

    fn shape(&self) -> (Vec<u64>, Vec<Vec<&str>>) {
        (
            self.grid.iter().map(|width| width.to_bits()).collect(),
            self.rows
                .iter()
                .map(|row| row.cells.iter().map(|cell| cell.story.as_str()).collect())
                .collect(),
        )
    }
}

pub fn layouts(stories: &Stories, story: &str) -> Result<Vec<(String, Layout)>, String> {
    let mut layouts = Vec::new();
    for key in stories.order.get(story).into_iter().flatten() {
        for (kind, payload) in &stories.paragraphs[key].leading {
            if kind != "table" {
                continue;
            }
            let layout = serde_json::to_value(payload)
                .and_then(serde_json::from_value)
                .map_err(|error| format!("a table in {story} has no layout: {error}"))?;
            layouts.push((key.clone(), layout));
        }
    }
    Ok(layouts)
}

pub fn positional_story_names(stories: &Stories) -> Result<HashMap<String, String>, String> {
    let mut cells = HashSet::new();
    for story in stories.order.keys() {
        for (_, layout) in layouts(stories, story)? {
            cells.extend(layout.cells().map(|(_, _, cell)| cell.story.clone()));
        }
    }
    let mut names = HashMap::new();
    for root in stories.order.keys().filter(|story| !cells.contains(*story)) {
        name_cells(stories, root, root, &mut names)?;
    }
    Ok(names)
}

fn name_cells(
    stories: &Stories,
    story: &str,
    named: &str,
    names: &mut HashMap<String, String>,
) -> Result<(), String> {
    for (index, (_, layout)) in layouts(stories, story)?.iter().enumerate() {
        for (row, column, cell) in layout.cells() {
            let name = format!("{named}:t{index}:r{row}c{column}");
            name_cells(stories, &cell.story, &name, names)?;
            names.insert(cell.story.clone(), name);
        }
    }
    Ok(())
}

pub type CellContent<'a> =
    dyn FnMut(&str, Option<&TableCell>) -> Result<Vec<BlockContent>, String> + 'a;

pub struct Anchors<'a> {
    pub position: &'a dyn Fn(&[BlockContent], &str) -> Option<usize>,
    pub ordinal: &'a dyn Fn(&str) -> Option<u32>,
}

pub enum Placed {
    Kept(usize),
    Restructured(usize),
    New { before_paragraph: Option<u32> },
}

pub fn rebuild_body_tables(
    content: &mut Vec<BlockContent>,
    edited: &Stories,
    before: &Stories,
    anchors: &Anchors,
    new_content: &mut CellContent,
) -> Result<Option<Vec<Placed>>, String> {
    let (was, now) = (layouts(before, "body")?, layouts(edited, "body")?);
    if shapes(&was) == shapes(&now) {
        return Ok(None);
    }
    let table_count = content
        .iter()
        .filter(|block| matches!(block, BlockContent::Table(_)))
        .count();
    if table_count != was.len() {
        return Err("the body's tables are not the ones the editor shows".to_owned());
    }
    let edited_tables: HashMap<&str, &Layout> = now
        .iter()
        .filter_map(|(_, layout)| Some((layout.id()?, layout)))
        .collect();
    let mut was_tables = was.iter().enumerate();
    let mut rebuilt = Vec::with_capacity(content.len());
    let mut placed = Vec::with_capacity(content.len());
    for block in content.drain(..) {
        let BlockContent::Table(table) = block else {
            rebuilt.push(block);
            placed.push(None);
            continue;
        };
        let (index, (_, source)) = was_tables.next().ok_or("a body table has no layout")?;
        let Some(layout) = source.id().and_then(|id| edited_tables.get(id)) else {
            continue;
        };
        if layout.shape() == source.shape() {
            rebuilt.push(BlockContent::Table(table));
            placed.push(Some(Placed::Kept(index)));
        } else {
            let table = restructured(&table, source, layout, new_content)?;
            rebuilt.push(BlockContent::Table(Arc::new(table)));
            placed.push(Some(Placed::Restructured(index)));
        }
    }
    let source_ids: HashSet<&str> = was.iter().filter_map(|(_, layout)| layout.id()).collect();
    for (anchor, layout) in &now {
        if layout.id().is_some_and(|id| source_ids.contains(id)) {
            continue;
        }
        let at = (anchors.position)(&rebuilt, anchor)
            .ok_or_else(|| format!("the new table before paragraph {anchor} has no place"))?;
        let table = new_table(layout, new_content)?;
        rebuilt.insert(at, BlockContent::Table(Arc::new(table)));
        placed.insert(
            at,
            Some(Placed::New {
                before_paragraph: (anchors.ordinal)(anchor),
            }),
        );
    }
    *content = rebuilt;
    Ok(Some(placed.into_iter().flatten().collect()))
}

pub fn edited_tables_restructured(
    placed: Vec<Placed>,
    was: &[BlockContent],
    now: &[BlockContent],
) -> Vec<Placed> {
    let tables = |blocks: &[BlockContent]| -> Vec<Option<Value>> {
        blocks
            .iter()
            .filter(|block| matches!(block, BlockContent::Table(_)))
            .map(|block| serde_json::to_value(block).ok())
            .collect()
    };
    let (was, now) = (tables(was), tables(now));
    placed
        .into_iter()
        .zip(&now)
        .map(|(placed, table)| match placed {
            Placed::Kept(index) if was.get(index) != Some(table) => Placed::Restructured(index),
            other => other,
        })
        .collect()
}

struct Element {
    name: String,
    depth: usize,
    span: Range<usize>,
}

struct Scanned {
    elements: Vec<Element>,
    namespaces: Vec<(String, String)>,
}

fn scanned(xml: &str) -> Result<Scanned, String> {
    let mut reader = Reader::from_str(xml);
    let (mut elements, mut namespaces, mut open) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|error| format!("the document part does not read: {error}"))?;
        let name =
            |element: &BytesStart| String::from_utf8_lossy(element.name().as_ref()).into_owned();
        match event {
            Event::Start(element) => {
                if open.is_empty() {
                    for attribute in element.attributes().flatten() {
                        let key = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
                        if let Some(prefix) = key.strip_prefix("xmlns:") {
                            let uri = String::from_utf8_lossy(&attribute.value).into_owned();
                            namespaces.push((prefix.to_owned(), uri));
                        }
                    }
                }
                open.push((name(&element), start));
            }
            Event::End(_) => {
                let (name, start) = open.pop().ok_or("the document part closes too much")?;
                elements.push(Element {
                    name,
                    depth: open.len(),
                    span: start..reader.buffer_position() as usize,
                });
            }
            Event::Empty(element) => elements.push(Element {
                name: name(&element),
                depth: open.len(),
                span: start..reader.buffer_position() as usize,
            }),
            Event::Eof => break,
            _ => {}
        }
    }
    elements.sort_by_key(|element| element.span.start);
    Ok(Scanned {
        elements,
        namespaces,
    })
}

impl Scanned {
    fn prefix(&self) -> Result<&str, String> {
        self.namespaces
            .iter()
            .find(|(_, uri)| uri == W)
            .map(|(prefix, _)| prefix.as_str())
            .ok_or_else(|| "the document part has no WordprocessingML prefix".to_owned())
    }

    fn body_children(&self, local: &str) -> Result<Vec<&Element>, String> {
        let name = format!("{}:{local}", self.prefix()?);
        Ok(self
            .elements
            .iter()
            .filter(|element| element.depth == 2 && element.name == name)
            .collect())
    }

    fn paragraphs(&self) -> Result<Vec<&Element>, String> {
        let name = format!("{}:p", self.prefix()?);
        Ok(self
            .elements
            .iter()
            .filter(|element| element.name == name)
            .collect())
    }
}

fn spliced_tables(source: &str, written: &str, placed: &[Placed]) -> Result<String, String> {
    let (from, to) = (scanned(source)?, scanned(written)?);
    if from.prefix()? != to.prefix()? {
        return Err("the saved document names WordprocessingML differently".to_owned());
    }
    let (source_tables, written_tables) = (from.body_children("tbl")?, to.body_children("tbl")?);
    if written_tables.len() != placed.len() {
        return Err("the saved document does not hold the tables it was given".to_owned());
    }
    let paragraphs = from.paragraphs()?;
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    let mut kept = HashSet::new();
    for (table, placed) in written_tables.iter().zip(placed) {
        let written_span = &written[table.span.clone()];
        match placed {
            Placed::Kept(index) => {
                kept.insert(*index);
            }
            Placed::Restructured(index) => {
                kept.insert(*index);
                edits.push((source_tables[*index].span.clone(), written_span));
            }
            Placed::New { before_paragraph } => {
                let at = before_paragraph
                    .and_then(|ordinal| paragraphs.get(ordinal as usize))
                    .filter(|paragraph| paragraph.depth == 2)
                    .ok_or("a new table sits beside a paragraph the source lacks")?
                    .span
                    .start;
                edits.push((at..at, written_span));
            }
        }
    }
    for (index, table) in source_tables.iter().enumerate() {
        if !kept.contains(&index) {
            edits.push((table.span.clone(), ""));
        }
    }
    for (prefix, uri) in &to.namespaces {
        let used = edits.iter().any(|(_, span)| {
            span.contains(&format!("<{prefix}:")) || span.contains(&format!(" {prefix}:"))
        });
        if used && !from.namespaces.contains(&(prefix.clone(), uri.clone())) {
            return Err(format!("the source document does not declare {prefix}"));
        }
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for (range, replacement) in edits {
        output.push_str(&source[cursor..range.start]);
        output.push_str(replacement);
        cursor = range.end;
    }
    output.push_str(&source[cursor..]);
    Ok(output)
}

pub fn with_source_around_tables(
    package: &[u8],
    document_path: &str,
    source: &str,
    placed: &[Placed],
) -> Result<Vec<u8>, String> {
    let zip_error = |error: zip::result::ZipError| error.to_string();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(package)).map_err(zip_error)?;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(zip_error)?;
        if file.name().map_err(zip_error)? != document_path {
            writer.raw_copy_file(file).map_err(zip_error)?;
            continue;
        }
        let mut written = String::new();
        file.read_to_string(&mut written)
            .map_err(|error| error.to_string())?;
        let options =
            zip::write::SimpleFileOptions::default().compression_method(file.compression());
        writer
            .start_file(document_path, options)
            .map_err(zip_error)?;
        writer
            .write_all(spliced_tables(source, &written, placed)?.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    Ok(writer.finish().map_err(zip_error)?.into_inner())
}

type Shape<'a> = (Option<&'a str>, (Vec<u64>, Vec<Vec<&'a str>>));

fn shapes(layouts: &[(String, Layout)]) -> Vec<Shape<'_>> {
    layouts
        .iter()
        .map(|(_, layout)| (layout.id(), layout.shape()))
        .collect()
}

fn restructured(
    table: &Table,
    was: &Layout,
    now: &Layout,
    new_content: &mut CellContent,
) -> Result<Table, String> {
    let fits = was.rows.len() == table.rows.len()
        && was
            .rows
            .iter()
            .zip(&table.rows)
            .all(|(layout, row)| layout.cells.len() == row.cells.len());
    if !fits {
        return Err("a table with merged or extra cells cannot change shape here".to_owned());
    }
    let places: HashMap<&str, (usize, usize)> = was
        .cells()
        .map(|(row, column, cell)| (cell.story.as_str(), (row, column)))
        .collect();
    let mut rows = Vec::with_capacity(now.rows.len());
    for layout_row in &now.rows {
        let mut cells = Vec::with_capacity(layout_row.cells.len());
        let (mut kept_row, mut template_row) = (None, None);
        for layout_cell in &layout_row.cells {
            if let Some((row, column)) = places.get(layout_cell.story.as_str()) {
                kept_row.get_or_insert(*row);
                cells.push(table.rows[*row].cells[*column].clone());
                continue;
            }
            let (row, column) = layout_cell.properties[SOURCE_CELL]
                .as_str()
                .and_then(|story| places.get(story))
                .ok_or_else(|| format!("new cell {} copies no source cell", layout_cell.story))?;
            template_row.get_or_insert(*row);
            let template = &table.rows[*row].cells[*column];
            let mut cell = new_cell(template.formatting.clone());
            if let Some(formatting) = cell.formatting.as_mut() {
                formatting.v_merge = None;
                formatting.grid_span = None;
            }
            cell.content = new_content(&layout_cell.story, Some(template))?;
            cells.push(cell);
        }
        let row = match (kept_row, template_row) {
            (Some(row), _) => TableRow {
                cells,
                ..table.rows[row].clone()
            },
            (None, Some(row)) => TableRow {
                formatting: table.rows[row].formatting.clone(),
                ..new_row(cells)
            },
            (None, None) => return Err("a table row has no cells".to_owned()),
        };
        rows.push(row);
    }
    Ok(Table {
        column_widths: Some(now.grid.clone()),
        rows,
        ..table.clone()
    })
}

fn new_row(cells: Vec<TableCell>) -> TableRow {
    TableRow {
        node_type: "tableRow".to_owned(),
        extra_attributes: None,
        formatting: None,
        property_changes: None,
        structural_change: None,
        cells,
        leading_bookmarks: None,
        trailing_bookmarks: None,
    }
}

fn new_cell(formatting: Option<docx_parse::formatting::TableCellFormatting>) -> TableCell {
    TableCell {
        node_type: "tableCell".to_owned(),
        formatting,
        property_changes: None,
        structural_change: None,
        content: Vec::new(),
        leading_bookmarks: None,
    }
}

fn measurement(properties: &Value) -> Value {
    match (
        properties["width"].as_f64(),
        properties["widthType"].as_str(),
    ) {
        (Some(value), Some(kind)) => json!({"value": value, "type": kind}),
        _ => Value::Null,
    }
}

fn model<T: serde::de::DeserializeOwned>(values: [(&str, Value); 2]) -> Result<T, String> {
    let present: serde_json::Map<String, Value> = values
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    serde_json::from_value(Value::Object(present))
        .map_err(|error| format!("table formatting: {error}"))
}

fn new_table(layout: &Layout, new_content: &mut CellContent) -> Result<Table, String> {
    let mut rows = Vec::with_capacity(layout.rows.len());
    for layout_row in &layout.rows {
        let mut cells = Vec::with_capacity(layout_row.cells.len());
        for layout_cell in &layout_row.cells {
            let properties = &layout_cell.properties;
            let mut cell = new_cell(Some(model([
                ("width", measurement(properties)),
                ("borders", properties["borders"].clone()),
            ])?));
            cell.content = new_content(&layout_cell.story, None)?;
            cells.push(cell);
        }
        rows.push(new_row(cells));
    }
    let properties = &layout.properties;
    Ok(Table {
        formatting: Some(model([
            ("width", measurement(properties)),
            ("styleId", properties["styleId"].clone()),
        ])?),
        column_widths: Some(layout.grid.clone()),
        rows,
        ..Table::empty()
    })
}
