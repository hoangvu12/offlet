use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use betteroffice_docx::fonts::{FontLoading, FontManager, FontSource, LastResortOffice};
use docx_edit::{EditCtx, EngineSession, FormatPolicy, GeometryRead, Loc, StoryRange};
use docx_layout::display_list::{DisplayList, DisplayPage, Primitive};
use docx_layout::hit::{self, CaretRect, HitRegion, RangeRect, VerticalDirection};
use docx_layout::measure_blocks::{FontRequirement, MeasurementConfig, measure_block};
use docx_layout::types::{BlockExtent, LayoutBlock, MeasuredBlock};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

const BODY: &str = "body";
const POSITION_KEYS: [&str; 4] = ["pmStart", "pmEnd", "docStart", "docEnd"];

pub struct Engine {
    engine: EngineSession,
    measurement: MeasurementConfig,
    chains: BTreeMap<String, Vec<u32>>,
    list: DisplayList,
    outline: Outline,
    mirror: Mirror,
    patch: Option<Patch>,
    edits: Vec<Edit>,
}

enum Edit {
    Insert(Loc, String),
    Delete(Loc, Loc),
}

struct Patch {
    para: String,
    page: usize,
    fragment: usize,
    block: Value,
    lines_height: f64,
    shown_height: f64,
    delta: i64,
}

struct Mirror {
    measured: Vec<Entry>,
    blocks: HashMap<String, usize>,
    paragraphs: HashMap<String, String>,
    options: Box<RawValue>,
    page_size: Value,
    page_gap: Value,
    pages: Vec<Value>,
}

#[derive(Deserialize)]
struct Kernel {
    measured: Vec<Entry>,
    options: Box<RawValue>,
}

#[derive(Deserialize)]
struct Entry {
    block: Box<RawValue>,
    measure: Box<RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    id: Option<Value>,
    para_id: Option<String>,
}

struct Paragraph {
    story: String,
    para: String,
    start: u64,
    length: u64,
    controls: Vec<[u64; 2]>,
}

struct Outline(Vec<Paragraph>);

impl Engine {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let engine = EngineSession::new(1);
        docx_edit::seed_from_docx(engine.doc(), bytes).map_err(|e| e.to_string())?;
        let package = docx_parse::parse_docx_s9_wire(
            bytes,
            docx_parse::S9ParseOptions {
                detect_variables: false,
                source_ordinals: true,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?
        .document
        .package;
        let package = serde_json::to_value(package).map_err(|e| e.to_string())?;
        let mut request = docx_edit::layout_request::region_layout_request(&package, 24.0);
        request["measurement"] = docx_edit::layout_request::measurement(&package);
        request["bodyStory"] = json!(BODY);
        let chains = font_chains(&engine.layout_font_requirements_json(&request.to_string())?)?;
        request["measurement"]["fontChains"] = json!(chains);
        let measurement =
            serde_json::from_value(request["measurement"].clone()).map_err(|e| e.to_string())?;
        engine.set_local_lowering(true);
        engine.layout_document_with_regions_retained(&request.to_string())?;
        let mut extras = json!({ "fontChains": chains });
        if let Some(headers_footers) = engine.retained_headers_footers_json()? {
            extras["headersFooters"] =
                serde_json::from_str(&headers_footers).map_err(|e| e.to_string())?;
        }
        engine.build_display_list_frame(&extras.to_string(), 0)?;
        let (list, outline, mirror) = snapshot(&engine)?;
        Ok(Self {
            engine,
            measurement,
            chains,
            list,
            outline,
            mirror,
            patch: None,
            edits: Vec::new(),
        })
    }

    pub fn page_count(&self) -> usize {
        self.list.pages.len()
    }

    pub fn page(&self, index: usize) -> Option<&DisplayPage> {
        self.list.pages.get(index)
    }

    pub fn insert(&mut self, at: &Loc, text: &str) -> Result<(), String> {
        let fast = at.story == BODY
            && !text.is_empty()
            && !text.chars().any(char::is_control)
            && self.prepare_patch(&at.para);
        if fast {
            let pos = self.outline.pos(at).ok_or("no such position")?;
            if self.patch_block(|block| insert_into_block(block, pos, text, at.offset == 0)) {
                let inserted = text.encode_utf16().count() as i64;
                self.queue_insert(at, text);
                self.outline.resize(at, inserted);
                return self.repaint(inserted).or_else(|_| self.flush());
            }
        }
        self.flush()?;
        self.edits.push(Edit::Insert(at.clone(), text.to_owned()));
        self.flush()
    }

    pub fn delete(&mut self, from: &Loc, to: &Loc) -> Result<(), String> {
        if from.story != to.story || (from.para == to.para && from.offset >= to.offset) {
            return Err("delete needs a forward range in one story".to_owned());
        }
        if from.story == BODY && from.para == to.para && self.prepare_patch(&from.para) {
            let start = self.outline.pos(from).ok_or("no such position")?;
            let end = self.outline.pos(to).ok_or("no such position")?;
            if self.patch_block(|block| delete_from_block(block, start, end)) {
                self.edits.push(Edit::Delete(from.clone(), to.clone()));
                self.outline.resize(from, start - end);
                return self.repaint(start - end).or_else(|_| self.flush());
            }
        }
        self.flush()?;
        self.edits.push(Edit::Delete(from.clone(), to.clone()));
        self.flush()
    }

    pub fn flush(&mut self) -> Result<(), String> {
        if self.edits.is_empty() {
            return Ok(());
        }
        let doc = self.engine.doc();
        let ctx = EditCtx::local("", "");
        for edit in self.edits.drain(..) {
            match edit {
                Edit::Insert(at, text) => {
                    let at = doc.locate(&at).map_err(|e| e.to_string())?;
                    doc.insert_text(&ctx, at, &text, FormatPolicy::Inherit)
                }
                Edit::Delete(from, to) => {
                    let start = doc.locate(&from).map_err(|e| e.to_string())?.index;
                    let end = doc.locate(&to).map_err(|e| e.to_string())?.index;
                    doc.delete_range(&ctx, StoryRange::new(from.story, start, end))
                }
            }
            .map_err(|e| e.to_string())?;
        }
        let epoch = self.engine.resident_caret_snapshot(None)?.frame_epoch;
        self.engine.apply_and_layout(BODY, epoch)?;
        (self.list, self.outline, self.mirror) = snapshot(&self.engine)?;
        self.patch = None;
        Ok(())
    }

    /// The document with every edit applied, as a save writes it.
    pub fn document(&mut self) -> Result<&docx_edit::EditingDoc, String> {
        self.flush()?;
        Ok(self.engine.doc())
    }

    pub fn hit(&self, page: usize, x: f64, y: f64) -> Option<Loc> {
        let hit = hit::hit_test_regions(&self.list, page, x, y)?;
        (hit.region == HitRegion::Body)
            .then_some(hit.pos)
            .flatten()
            .and_then(|pos| self.outline.loc(pos))
    }

    pub fn caret(&self, at: &Loc) -> Option<CaretRect> {
        hit::caret_rect(&self.list, self.outline.pos(at)?)
    }

    pub fn range_rects(&self, from: &Loc, to: &Loc) -> Vec<RangeRect> {
        match (self.outline.pos(from), self.outline.pos(to)) {
            (Some(from), Some(to)) => hit::range_rects(&self.list, from, to),
            _ => Vec::new(),
        }
    }

    pub fn vertical_move(
        &self,
        at: &Loc,
        direction: VerticalDirection,
        goal_x: Option<f64>,
    ) -> Option<(Loc, f64)> {
        let moved = hit::vertical_move(&self.list, self.outline.pos(at)?, direction, goal_x)?;
        Some((self.outline.loc(moved.position)?, moved.goal_x))
    }

    fn queue_insert(&mut self, at: &Loc, text: &str) {
        if let Some(Edit::Insert(last, typed)) = self.edits.last_mut()
            && last.story == at.story
            && last.para == at.para
            && last.offset + typed.encode_utf16().count() as u32 == at.offset
        {
            typed.push_str(text);
            return;
        }
        self.edits.push(Edit::Insert(at.clone(), text.to_owned()));
    }

    fn prepare_patch(&mut self, para: &str) -> bool {
        if self.patch.as_ref().is_some_and(|patch| patch.para == para) {
            return true;
        }
        if self.flush().is_err() {
            return false;
        }
        self.patch = self.start_patch(para);
        self.patch.is_some()
    }

    fn start_patch(&self, para: &str) -> Option<Patch> {
        let key = self.mirror.paragraphs.get(para)?;
        let mut found = self
            .mirror
            .pages
            .iter()
            .enumerate()
            .flat_map(|(page, value)| {
                value["fragments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter(|(_, fragment)| block_key(&fragment["blockId"]) == *key)
                    .map(move |(index, fragment)| (page, index, fragment))
            });
        let (page, fragment, value) = found.next()?;
        if found.next().is_some()
            || value["kind"] != "paragraph"
            || value["fromLine"] != 0
            || value["carriedToNext"] == true
        {
            return None;
        }
        let entry = &self.mirror.measured[self.mirror.blocks[key]];
        let Ok(BlockExtent::Paragraph(extent)) = serde_json::from_str(entry.measure.get()) else {
            return None;
        };
        if value["toLine"].as_u64()? != extent.lines.len() as u64 {
            return None;
        }
        let lines_height = extent.lines.iter().map(|line| line.line_height).sum();
        Some(Patch {
            para: para.to_owned(),
            page,
            fragment,
            block: serde_json::from_str(entry.block.get()).ok()?,
            lines_height,
            shown_height: lines_height,
            delta: 0,
        })
    }

    fn patch_block(&mut self, edit: impl FnOnce(&mut Value) -> Option<()>) -> bool {
        let Some(patch) = &mut self.patch else {
            return false;
        };
        let mut block = patch.block.clone();
        if edit(&mut block).is_none() {
            self.patch = None;
            return false;
        }
        patch.block = block;
        true
    }

    fn repaint(&mut self, step: i64) -> Result<(), String> {
        let patch = self.patch.as_mut().ok_or("no patch")?;
        patch.delta += step;
        let page = &self.mirror.pages[patch.page];
        let fragments = page["fragments"]
            .as_array()
            .ok_or("page has no fragments")?;
        let mut block: LayoutBlock =
            serde_json::from_value(patch.block.clone()).map_err(|e| e.to_string())?;
        let original = &fragments[patch.fragment];
        let width = original["width"].as_f64().ok_or("fragment has no width")?;
        let measure = measure_block(&mut block, width, &self.measurement)?;
        let BlockExtent::Paragraph(extent) = &measure else {
            return Err("the paragraph measured as another kind".to_owned());
        };
        let height: f64 = extent.lines.iter().map(|line| line.line_height).sum();
        let grown = height - patch.lines_height;
        let mut edited = original.clone();
        edited["toLine"] = json!(extent.lines.len());
        edited["height"] = json!(original["height"].as_f64().unwrap_or(0.0) + grown);
        shift_value(&mut edited["pmEnd"], patch.delta);
        let mut placed = vec![edited];
        let mut measured = vec![
            serde_json::to_string(&MeasuredBlock { block, measure }).map_err(|e| e.to_string())?,
        ];
        let reflow = height != patch.shown_height;
        if reflow {
            for fragment in &fragments[patch.fragment + 1..] {
                let mut fragment = fragment.clone();
                fragment["y"] = json!(fragment["y"].as_f64().unwrap_or(0.0) + grown);
                shift_positions(&mut fragment, patch.delta);
                let key = block_key(&fragment["blockId"]);
                let index = *self
                    .mirror
                    .blocks
                    .get(&key)
                    .ok_or("fragment has no block")?;
                let entry = &self.mirror.measured[index];
                let mut block: Value =
                    serde_json::from_str(entry.block.get()).map_err(|e| e.to_string())?;
                shift_positions(&mut block, patch.delta);
                measured.push(format!(
                    r#"{{"block":{block},"measure":{}}}"#,
                    entry.measure.get()
                ));
                placed.push(fragment);
            }
        }
        for fragment in &mut placed {
            if let Some(fragment) = fragment.as_object_mut() {
                fragment.remove("resolvedLines");
            }
        }
        let mut shell = page.clone();
        shell["fragments"] = Value::Array(placed);
        let input = format!(
            r#"{{"measured":[{}],"options":{},"layout":{{"pageSize":{},"pageGap":{},"pages":[{}]}},"fontChains":{}}}"#,
            measured.join(","),
            self.mirror.options.get(),
            self.mirror.page_size,
            self.mirror.page_gap,
            shell,
            json!(self.chains),
        );
        let built = docx_layout::build_display_list_value(&input)?;
        let rebuilt = built
            .pages
            .into_iter()
            .next()
            .ok_or("the build has no page")?
            .primitives;

        let para = patch.para.as_str();
        let shown = &mut self.list.pages[patch.page];
        let body = shown.watermark_primitive_count.unwrap_or(0);
        let first = shown.primitives[body..]
            .iter()
            .position(|primitive| para_id(primitive) == Some(para))
            .ok_or("the edited paragraph is not on its page")?
            + body;
        let end = if reflow {
            shown.primitives.len()
        } else {
            first
                + shown.primitives[first..]
                    .iter()
                    .take_while(|primitive| para_id(primitive) == Some(para))
                    .count()
        };
        shift_primitives(&mut shown.primitives[end..], step);
        shown.primitives.splice(first..end, rebuilt);
        for later in &mut self.list.pages[patch.page + 1..] {
            let body = later.watermark_primitive_count.unwrap_or(0);
            shift_primitives(&mut later.primitives[body..], step);
        }
        patch.shown_height = height;
        Ok(())
    }
}

fn snapshot(engine: &EngineSession) -> Result<(DisplayList, Outline, Mirror), String> {
    let list = engine
        .with_display_list(Clone::clone)
        .ok_or("the display list is not built")?;
    let GeometryRead::Value(stories) = engine.doc().geometry_position_outline(BODY) else {
        return Err("the position outline is unavailable".to_owned());
    };
    let mut paragraphs: Vec<Paragraph> = stories
        .into_iter()
        .flat_map(|(story, outline)| {
            outline
                .paragraphs
                .into_iter()
                .map(move |paragraph| Paragraph {
                    story: story.clone(),
                    para: paragraph.para_id,
                    start: outline.content_start + paragraph.display_start,
                    length: paragraph.length,
                    controls: paragraph.controls,
                })
        })
        .collect();
    paragraphs.sort_by_key(|paragraph| paragraph.start);

    let kernel: Kernel =
        serde_json::from_str(&engine.retained_kernel_inputs_json()?).map_err(|e| e.to_string())?;
    let mut blocks = HashMap::new();
    let mut paragraph_blocks = HashMap::new();
    for (index, entry) in kernel.measured.iter().enumerate() {
        let Ok(block) = serde_json::from_str::<Head>(entry.block.get()) else {
            continue;
        };
        let Some(id) = block.id else { continue };
        let key = block_key(&id);
        if let Some(para) = block.para_id {
            paragraph_blocks.insert(para, key.clone());
        }
        blocks.entry(key).or_insert(index);
    }
    let mut layout: Value =
        serde_json::from_str(&engine.retained_layout_json()?).map_err(|e| e.to_string())?;
    let mut layout = layout["layout"].take();
    let Value::Array(pages) = layout["pages"].take() else {
        return Err("the layout has no pages".to_owned());
    };
    Ok((
        list,
        Outline(paragraphs),
        Mirror {
            measured: kernel.measured,
            blocks,
            paragraphs: paragraph_blocks,
            options: kernel.options,
            page_size: layout["pageSize"].clone(),
            page_gap: layout["pageGap"].clone(),
            pages,
        },
    ))
}

impl Outline {
    fn find(&self, loc: &Loc) -> Option<usize> {
        self.0
            .iter()
            .position(|paragraph| paragraph.story == loc.story && paragraph.para == loc.para)
    }

    fn pos(&self, loc: &Loc) -> Option<i64> {
        let paragraph = &self.0[self.find(loc)?];
        let offset = u64::from(loc.offset);
        let extra: u64 = paragraph
            .controls
            .iter()
            .filter(|[at, _]| *at < offset)
            .map(|[_, units]| units.saturating_sub(1))
            .sum();
        i64::try_from(paragraph.start + 1 + offset + extra).ok()
    }

    fn loc(&self, pos: i64) -> Option<Loc> {
        let pos = u64::try_from(pos).ok()?;
        let at = self.0.partition_point(|paragraph| paragraph.start < pos);
        let paragraph = self.0.get(at.checked_sub(1)?)?;
        let display = pos - (paragraph.start + 1);
        if display > paragraph.length {
            return None;
        }
        let mut extra = 0;
        for [at, units] in &paragraph.controls {
            let start = at + extra;
            if display <= start {
                break;
            }
            if display < start + units {
                return Some(paragraph.loc(*at));
            }
            extra += units.saturating_sub(1);
        }
        Some(paragraph.loc(display - extra))
    }

    fn resize(&mut self, loc: &Loc, delta: i64) {
        let Some(index) = self.find(loc) else { return };
        let start = self.0[index].start;
        self.0[index].length = self.0[index].length.saturating_add_signed(delta);
        for paragraph in &mut self.0 {
            if paragraph.start > start {
                paragraph.start = paragraph.start.saturating_add_signed(delta);
            }
        }
    }
}

impl Paragraph {
    fn loc(&self, offset: u64) -> Loc {
        Loc {
            story: self.story.clone(),
            para: self.para.clone(),
            offset: u32::try_from(offset).unwrap_or(u32::MAX),
        }
    }
}

fn block_key(id: &Value) -> String {
    match id {
        Value::String(id) => id.clone(),
        other => other.to_string(),
    }
}

fn para_id(primitive: &Primitive) -> Option<&str> {
    attrs(primitive)?.para_id.as_deref()
}

fn attrs(primitive: &Primitive) -> Option<&docx_layout::display_list::DocAttrs> {
    match primitive {
        Primitive::Text(p) => Some(&p.attrs),
        Primitive::GlyphRun(p) => Some(&p.attrs),
        Primitive::Rect(p) => Some(&p.attrs),
        Primitive::Line(p) => Some(&p.attrs),
        Primitive::Image(p) => Some(&p.attrs),
        Primitive::Shape(p) => Some(&p.attrs),
        Primitive::Decoration(p) => Some(&p.attrs),
    }
}

fn shift_primitives(primitives: &mut [Primitive], delta: i64) {
    for primitive in primitives {
        let attrs = match primitive {
            Primitive::Text(p) => &mut p.attrs,
            Primitive::GlyphRun(p) => &mut p.attrs,
            Primitive::Rect(p) => &mut p.attrs,
            Primitive::Line(p) => &mut p.attrs,
            Primitive::Image(p) => &mut p.attrs,
            Primitive::Shape(p) => &mut p.attrs,
            Primitive::Decoration(p) => &mut p.attrs,
        };
        for position in [
            &mut attrs.doc_start,
            &mut attrs.doc_end,
            &mut attrs.fragment_doc_start,
            &mut attrs.fragment_doc_end,
        ]
        .into_iter()
        .flatten()
        {
            *position += delta;
        }
    }
}

fn shift_value(value: &mut Value, delta: i64) {
    if let Some(number) = value.as_f64() {
        *value = json!(number + delta as f64);
    }
}

fn shift_positions(value: &mut Value, delta: i64) {
    shift_positions_from(value, f64::NEG_INFINITY, delta);
}

fn shift_positions_from(value: &mut Value, from: f64, delta: i64) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                if POSITION_KEYS.contains(&key.as_str()) {
                    if field.as_f64().is_some_and(|at| at >= from) {
                        shift_value(field, delta);
                    }
                } else {
                    shift_positions_from(field, from, delta);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                shift_positions_from(item, from, delta);
            }
        }
        _ => {}
    }
}

fn text_run_at(runs: &[Value], pos: f64, at_paragraph_start: bool) -> Option<usize> {
    let is_text = |run: &Value| run["kind"] == "text";
    let span = |run: &Value| Some((run["pmStart"].as_f64()?, run["pmEnd"].as_f64()?));
    runs.iter()
        .position(|run| is_text(run) && span(run).is_some_and(|(s, e)| s < pos && pos <= e))
        .or_else(|| {
            at_paragraph_start
                .then(|| {
                    runs.iter()
                        .position(|run| is_text(run) && span(run).is_some_and(|(s, _)| s == pos))
                })
                .flatten()
        })
}

fn insert_into_block(block: &mut Value, pos: i64, text: &str, at_start: bool) -> Option<()> {
    let delta = text.encode_utf16().count() as i64;
    let runs = block["runs"].as_array()?;
    let target = text_run_at(runs, pos as f64, at_start)?;
    let start = runs[target]["pmStart"].as_f64()?;
    let edited = utf16_splice(
        runs[target]["text"].as_str()?,
        (pos as f64 - start) as usize,
        0,
        text,
    )?;
    shift_outside_runs(block, pos as f64, delta);
    let runs = block["runs"].as_array_mut()?;
    for run in &mut runs[target + 1..] {
        shift_positions(run, delta);
    }
    runs[target]["text"] = json!(edited);
    shift_value(&mut runs[target]["pmEnd"], delta);
    Some(())
}

fn delete_from_block(block: &mut Value, start: i64, end: i64) -> Option<()> {
    let removed = end - start;
    let runs = block["runs"].as_array()?;
    let target = text_run_at(runs, end as f64, false)?;
    let run_start = runs[target]["pmStart"].as_f64()?;
    let run_end = runs[target]["pmEnd"].as_f64()?;
    if (start as f64) < run_start || run_end - run_start <= removed as f64 {
        return None;
    }
    let edited = utf16_splice(
        runs[target]["text"].as_str()?,
        (start as f64 - run_start) as usize,
        removed as usize,
        "",
    )?;
    shift_outside_runs(block, end as f64, -removed);
    let runs = block["runs"].as_array_mut()?;
    for run in &mut runs[target + 1..] {
        shift_positions(run, -removed);
    }
    runs[target]["text"] = json!(edited);
    shift_value(&mut runs[target]["pmEnd"], -removed);
    Some(())
}

fn shift_outside_runs(block: &mut Value, from: f64, delta: i64) {
    let Some(fields) = block.as_object_mut() else {
        return;
    };
    for (key, field) in fields.iter_mut() {
        if key == "runs" || key == "pmStart" {
            continue;
        }
        if key == "pmEnd" {
            shift_value(field, delta);
        } else {
            shift_positions_from(field, from, delta);
        }
    }
}

fn utf16_splice(text: &str, at: usize, removed: usize, inserted: &str) -> Option<String> {
    let byte = |units: usize| {
        let mut seen = 0;
        for (index, ch) in text.char_indices() {
            if seen == units {
                return Some(index);
            }
            seen += ch.len_utf16();
            if seen > units {
                return None;
            }
        }
        (seen == units).then_some(text.len())
    };
    let (from, to) = (byte(at)?, byte(at + removed)?);
    Some([&text[..from], inserted, &text[to..]].concat())
}

thread_local! {
    static FONT_CHAINS: RefCell<BTreeMap<String, Vec<u32>>> = const { RefCell::new(BTreeMap::new()) };
}

fn chain_key(family: &str, bold: bool, italic: bool) -> String {
    format!(
        "{}|{}|{}",
        family.trim().to_lowercase(),
        u8::from(bold),
        u8::from(italic)
    )
}

fn font_chains(requirements: &str) -> Result<BTreeMap<String, Vec<u32>>, String> {
    let requirements: Vec<Value> = serde_json::from_str(requirements).map_err(|e| e.to_string())?;
    let mut manager = None;
    let mut chains = BTreeMap::new();
    for value in &requirements {
        let requirement = FontRequirement {
            key: String::new(),
            family: value["family"].as_str().unwrap_or_default().to_owned(),
            bold: value["bold"].as_bool().unwrap_or(false),
            italic: value["italic"].as_bool().unwrap_or(false),
            scripts: value["scripts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|script| script.as_str().map(str::to_owned))
                .collect(),
            characters: Default::default(),
        };
        let key = chain_key(&requirement.family, requirement.bold, requirement.italic);
        if let Some(chain) = FONT_CHAINS.with_borrow(|known| known.get(&key).cloned()) {
            chains.insert(key, chain);
            continue;
        }
        let family = match requirement.family.trim() {
            "" => "Calibri",
            family => family,
        };
        if manager.is_none() {
            manager = Some(
                FontManager::new(&FontSource::default(), FontLoading::default())
                    .map_err(|e| e.to_string())?,
            );
        }
        let (faces, _) = manager
            .as_ref()
            .expect("created above")
            .resolve_with_glyph_fallback(
                family,
                requirement.bold,
                requirement.italic,
                &requirement.scripts,
                LastResortOffice::Word,
            );
        let mut chain = Vec::with_capacity(faces.len());
        for face in &faces {
            let base =
                docx_layout::register_measure_font_bytes(face.load().map_err(|e| e.to_string())?)?;
            chain.push(docx_layout::register_substitute_measure_font_id(
                base,
                face.measure_as.as_deref().unwrap_or(family),
            )?);
        }
        FONT_CHAINS.with_borrow_mut(|known| known.insert(key.clone(), chain.clone()));
        chains.insert(key, chain);
    }
    if let Some(head) = chains
        .get(&chain_key("Calibri", false, false))
        .and_then(|chain| chain.first().copied())
    {
        chains.insert(
            docx_layout::display_list::PARAGRAPH_MARK_FACE.to_owned(),
            vec![head],
        );
    }
    Ok(chains)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use docx_edit::Loc;
    use docx_layout::display_list::{DisplayPage, Primitive};
    use docx_layout::hit::VerticalDirection;

    use super::Engine;

    const WORDS: [&str; 12] = [
        "lorem", "ipsum", "dolor", "sit", "amet", "magna", "aliqua", "enim", "minim", "veniam",
        "quis", "nostrud",
    ];

    fn sentence(seed: usize, words: usize) -> String {
        (0..words)
            .map(|index| WORDS[(seed * 7 + index * 5) % WORDS.len()])
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn para(index: usize) -> String {
        format!("{:08X}", 0x1000_0000 + index)
    }

    fn docx(pages: &[Vec<String>]) -> Vec<u8> {
        let mut body = String::new();
        let mut index = 0;
        for (page, paragraphs) in pages.iter().enumerate() {
            for (at, text) in paragraphs.iter().enumerate() {
                index += 1;
                let break_before = if page > 0 && at == 0 {
                    "<w:pPr><w:pageBreakBefore/></w:pPr>"
                } else {
                    ""
                };
                body.push_str(&format!(
                    r#"<w:p w14:paraId="{}">{break_before}<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#,
                    para(index)
                ));
            }
        }
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
        );
        let parts = [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned(),
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
            ),
            ("word/document.xml", document),
        ];
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, content) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn at(index: usize, offset: u32) -> Loc {
        Loc {
            story: "body".to_owned(),
            para: para(index),
            offset,
        }
    }

    fn shown_text(engine: &Engine, index: usize) -> String {
        let para = para(index);
        (0..engine.page_count())
            .flat_map(|page| &engine.page(page).unwrap().primitives)
            .filter_map(|primitive| match primitive {
                Primitive::GlyphRun(run)
                    if run.attrs.para_id.as_deref() == Some(para.as_str())
                        && run.attrs.doc_start.is_some() =>
                {
                    Some(run.text.as_str())
                }
                _ => None,
            })
            .collect()
    }

    fn type_text(engine: &mut Engine, at: &Loc, text: &str) {
        for (index, ch) in text.chars().enumerate() {
            let at = Loc {
                offset: at.offset + index as u32,
                ..at.clone()
            };
            engine.insert(&at, &ch.to_string()).unwrap();
        }
    }

    fn pages(engine: &Engine) -> Vec<DisplayPage> {
        (0..engine.page_count())
            .map(|page| engine.page(page).unwrap().clone())
            .collect()
    }

    #[test]
    fn typed_text_and_caret_are_right_after_flush() {
        let original = sentence(1, 30);
        let mut engine = Engine::open(&docx(&[vec![
            sentence(0, 20),
            original.clone(),
            sentence(2, 20),
        ]]))
        .unwrap();

        type_text(&mut engine, &at(2, 10), "hello");
        engine.flush().unwrap();

        assert_eq!(
            shown_text(&engine, 2),
            format!("{}hello{}", &original[..10], &original[10..])
        );
        let o = engine
            .page(0)
            .unwrap()
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::GlyphRun(run)
                    if run.attrs.para_id.as_deref() == Some(para(2).as_str())
                        && run.text == "o"
                        && engine.hit(0, run.glyphs[0].x + 1.0, run.glyphs[0].y - 3.0)
                            == Some(at(2, 14)) =>
                {
                    Some(run.glyphs[0].clone())
                }
                _ => None,
            })
            .expect("the typed o, hit at offset 14");
        let caret = engine.caret(&at(2, 15)).unwrap();
        assert_eq!(caret.page_index, 0);
        assert!(
            (caret.x - (o.x + o.advance)).abs() < 0.5,
            "caret {caret:?} after {o:?}"
        );
        let before = engine.caret(&at(2, 10)).unwrap();
        let rects = engine.range_rects(&at(2, 10), &at(2, 15));
        assert_eq!(rects.len(), 1, "{rects:?}");
        assert!(
            (rects[0].x - before.x).abs() < 0.5
                && (rects[0].x + rects[0].width - caret.x).abs() < 0.5,
            "{rects:?} from {before:?} to {caret:?}"
        );
        let (below, _) = engine
            .vertical_move(&at(2, 15), VerticalDirection::Down, None)
            .unwrap();
        let below = engine.caret(&below).unwrap();
        assert!(
            below.y > caret.y && (below.x - caret.x).abs() < 10.0,
            "{below:?} under {caret:?}"
        );
    }

    #[test]
    fn patched_pages_match_a_full_relayout() {
        let mut engine = Engine::open(&docx(&[
            vec![sentence(0, 40), sentence(1, 25), sentence(2, 40)],
            vec![sentence(3, 40), sentence(4, 40)],
        ]))
        .unwrap();
        let check = |engine: &mut Engine, label: &str| {
            let patched = pages(engine);
            engine.flush().unwrap();
            assert!(
                patched == pages(engine),
                "{label}: the patched pages differ from the full relayout"
            );
        };

        type_text(&mut engine, &at(2, 12), "abc");
        check(&mut engine, "typing inside a line");

        type_text(&mut engine, &at(2, 0), "Start ");
        engine.delete(&at(2, 20), &at(2, 23)).unwrap();
        check(&mut engine, "typing at the paragraph start, then deleting");

        type_text(
            &mut engine,
            &at(2, 30),
            &" consectetur adipiscing".repeat(4),
        );
        check(&mut engine, "typing across a line wrap");

        type_text(&mut engine, &at(4, 5), "xyz");
        check(&mut engine, "typing on the second page");
    }

    #[test]
    fn typing_across_a_page_break_flows_onto_the_next_page() {
        let paragraphs: Vec<String> = (0..60).map(|seed| sentence(seed, 18)).collect();
        let mut engine = Engine::open(&docx(&[paragraphs.clone()])).unwrap();
        let last_on_first_page = (1..=paragraphs.len())
            .rev()
            .find(|&index| engine.caret(&at(index, 0)).unwrap().page_index == 0)
            .unwrap();
        let end = paragraphs[last_on_first_page - 1].len() as u32;
        let typed = " sed do eiusmod tempor incididunt ut labore".repeat(8);

        type_text(&mut engine, &at(last_on_first_page, end), &typed);
        engine.flush().unwrap();

        assert_eq!(
            shown_text(&engine, last_on_first_page),
            format!("{}{typed}", paragraphs[last_on_first_page - 1])
        );
        let caret = engine
            .caret(&at(last_on_first_page, end + typed.len() as u32))
            .unwrap();
        assert_eq!(caret.page_index, 1, "the typed end flowed onto page 2");
        assert_eq!(
            engine
                .caret(&at(last_on_first_page + 1, 0))
                .unwrap()
                .page_index,
            1
        );
    }
}
