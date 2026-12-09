use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use betteroffice_docx::fonts::{FontLoading, FontManager, FontSource, LastResortOffice};
use docx_edit::{
    DocUndoManager, EditCtx, EditingDoc, EngineSession, FormatPolicy, GeometryRead, ListKind, Loc,
    MergeDirection, ParaAttrDelta, ParaSelector, Position, RichRun, SegmentContent, StoryRange,
};
use docx_layout::display_list::{DisplayList, DisplayPage, GlyphRunPrimitive, Primitive};
use docx_layout::hit::{self, CaretRect, HitRegion, RangeRect, VerticalDirection};
use docx_layout::measure_blocks::{FontRequirement, MeasurementConfig, measure_block};
use docx_layout::types::{BlockExtent, LayoutBlock, MeasuredBlock};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;
use yrs::Any;

#[path = "engine/find.rs"]
pub mod find;
#[path = "engine/formatting.rs"]
pub mod formatting;

use formatting::Marks;

const BODY: &str = "body";
const POSITION_KEYS: [&str; 4] = ["pmStart", "pmEnd", "docStart", "docEnd"];
const OBJECT: u16 = 0xFFFC;
const FIRST_PAGES: usize = 3;

pub struct Engine {
    engine: EngineSession,
    request: Value,
    measurement: MeasurementConfig,
    chains: BTreeMap<String, Vec<u32>>,
    layout: Layout,
    mirror: Option<Mirror>,
    patch: Option<Patch>,
    edits: Vec<Edit>,
    history: DocUndoManager,
    change: Option<Change>,
    selection: Option<Selection>,
    pending: Option<Marks>,
    styles: formatting::StyleList,
    source: Vec<u8>,
}

pub type Selection = (Loc, Loc);

pub type Attrs = BTreeMap<String, Any>;

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String, Attrs),
    Break,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipParagraph {
    pub pieces: Vec<Piece>,
    pub list: Option<ListKind>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Edited,
    Stepped,
}

enum Edit {
    Insert(Loc, String),
    Delete(Loc, Loc),
}

struct Patch {
    para: String,
    key: String,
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

#[derive(Clone)]
struct Paragraph {
    story: String,
    para: String,
    text: Vec<u16>,
    start: u64,
    length: u64,
    controls: Vec<[u64; 2]>,
    lead: u32,
    marks: Vec<(u32, Marks)>,
    look: formatting::Look,
}

#[derive(Clone)]
struct Outline(Vec<Paragraph>);

#[derive(Clone)]
pub struct Layout {
    list: DisplayList,
    outline: Outline,
}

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
        let styles = formatting::quick_styles(package.styles.as_ref());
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
        engine.set_display_window(Some(0..FIRST_PAGES));
        engine.build_display_list_frame(&display_extras(&engine, &chains)?, 0)?;
        let layout = snapshot(&engine)?;
        let history = engine.doc().undo_manager();
        let selection = layout.first().map(|at| (at.clone(), at));
        Ok(Self {
            engine,
            request,
            measurement,
            chains,
            layout,
            mirror: None,
            patch: None,
            edits: Vec::new(),
            history,
            change: None,
            selection,
            pending: None,
            styles,
            source: bytes.to_vec(),
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn build_rest(&mut self) -> Result<bool, String> {
        let unbuilt: Vec<usize> = (0..self.layout.list.pages.len())
            .filter(|&page| self.layout.list.pages[page].unbuilt)
            .collect();
        if unbuilt.is_empty() {
            return Ok(false);
        }
        let epoch = self.engine.resident_caret_snapshot(None)?.frame_epoch;
        self.engine.build_display_pages_frame(&unbuilt, epoch)?;
        self.engine.set_display_window(None);
        self.layout.list = self
            .engine
            .with_display_list(Clone::clone)
            .ok_or("the display list is not built")?;
        Ok(true)
    }

    pub fn insert(&mut self, at: &Loc, text: &str) -> Result<(), String> {
        self.change = Some(Change::Edited);
        let fast = at.story == BODY
            && !text.is_empty()
            && !text.chars().any(char::is_control)
            && self.prepare_patch(&at.para);
        if fast {
            let pos = self.layout.outline.pos(at).ok_or("no such position")?;
            if self.patch_block(|block| insert_into_block(block, pos, text, at.offset == 0)) {
                let inserted = text.encode_utf16().count() as i64;
                self.queue_insert(at, text);
                self.layout.outline.splice(at, inserted, 0, text);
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
        self.change = Some(Change::Edited);
        if from.story == BODY && from.para == to.para && self.prepare_patch(&from.para) {
            let start = self.layout.outline.pos(from).ok_or("no such position")?;
            let end = self.layout.outline.pos(to).ok_or("no such position")?;
            if self.patch_block(|block| delete_from_block(block, start, end)) {
                self.edits.push(Edit::Delete(from.clone(), to.clone()));
                self.layout.outline.splice(from, start - end, to.offset - from.offset, "");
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
        self.history.add_undo_barrier();
        let doc = self.engine.doc();
        let ctx = edit_ctx();
        for edit in std::mem::take(&mut self.edits) {
            match edit {
                Edit::Insert(at, text) => doc.insert_text(&ctx, self.locate(&at)?, &text, FormatPolicy::Inherit),
                Edit::Delete(from, to) => {
                    let range = StoryRange::new(from.story.clone(), self.locate(&from)?.index, self.locate(&to)?.index);
                    doc.delete_range(&ctx, range)
                }
            }
            .map_err(|e| e.to_string())?;
        }
        self.relayout()
    }

    pub fn has_pending(&self) -> bool {
        !self.edits.is_empty()
    }

    pub fn undo(&mut self, redo: bool) -> Result<bool, String> {
        self.flush()?;
        let stepped = if redo {
            self.history.redo()
        } else {
            self.history.undo()
        };
        if !stepped {
            return Ok(false);
        }
        self.history.add_undo_barrier();
        self.change = Some(Change::Stepped);
        let before = self.layout.outline.clone();
        self.relayout()?;
        if let Some(at) = changed_at(&before, &self.layout.outline) {
            self.put(at);
        }
        Ok(true)
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    pub fn select(&mut self, anchor: Loc, head: Loc) {
        if self.selection.as_ref() != Some(&(anchor.clone(), head.clone())) {
            self.pending = None;
        }
        self.selection = Some((anchor, head));
    }

    pub fn type_text(&mut self, back: u32, text: &str) -> Result<(), String> {
        let mut at = self.take_selection()?;
        if back > 0 {
            let from = Loc {
                offset: at.offset.saturating_sub(back),
                ..at.clone()
            };
            self.delete(&from, &at)?;
            at = from;
        }
        if !text.is_empty() {
            self.insert(&at, text)?;
            let end = Loc { offset: at.offset + text.encode_utf16().count() as u32, ..at.clone() };
            self.mark_typed(&at, &end)?;
            at = end;
        }
        self.put(at);
        Ok(())
    }

    pub fn backspace(&mut self, word: bool) -> Result<(), String> {
        let (anchor, head) = self.selection.clone().ok_or("there is no caret")?;
        if anchor != head || head.offset > 0 {
            let from = match anchor == head {
                true => self.layout.step(&head, false, word).ok_or("no such position")?,
                false => anchor,
            };
            self.select(from, head);
            return self.type_text(0, "");
        }
        self.merge(&head.para, MergeDirection::Backward)
    }

    pub fn delete_forward(&mut self, word: bool) -> Result<(), String> {
        let (anchor, head) = self.selection.clone().ok_or("there is no caret")?;
        if anchor != head || !self.layout.is_paragraph_end(&head) {
            let to = match anchor == head {
                true => self.layout.step(&head, true, word).ok_or("no such position")?,
                false => anchor,
            };
            self.select(head, to);
            return self.type_text(0, "");
        }
        self.merge(&head.para, MergeDirection::Forward)?;
        self.put(head);
        Ok(())
    }

    pub fn enter(&mut self) -> Result<(), String> {
        let at = self.take_selection()?;
        self.flush()?;
        self.history.add_undo_barrier();
        let position = self.locate(&at)?;
        let split = self
            .engine
            .doc()
            .split_paragraph(&edit_ctx(), position, None)
            .map_err(|e| e.to_string())?;
        self.change = Some(Change::Edited);
        self.relayout()?;
        self.put(Loc {
            story: at.story,
            para: split.second_para_id,
            offset: 0,
        });
        Ok(())
    }

    pub fn line_break(&mut self) -> Result<(), String> {
        let at = self.take_selection()?;
        self.flush()?;
        self.history.add_undo_barrier();
        let doc = self.engine.doc();
        let position = doc.locate(&at).map_err(|e| e.to_string())?;
        doc.insert_hard_break(&edit_ctx(), position).map_err(|e| e.to_string())?;
        self.change = Some(Change::Edited);
        self.relayout()?;
        self.put(Loc { offset: at.offset + 1, ..at });
        Ok(())
    }

    pub fn copy(&mut self) -> Result<Vec<ClipParagraph>, String> {
        self.flush()?;
        let Some((anchor, head)) = self.selection.clone().filter(|(anchor, head)| anchor != head) else {
            return Ok(Vec::new());
        };
        let (from, to) = match self.layout.order(&anchor, &head).is_le() {
            true => (anchor, head),
            false => (head, anchor),
        };
        let outline = &self.layout.outline;
        let (first, last) = (outline.find(&from).ok_or("no such position")?, outline.find(&to).ok_or("no such position")?);
        let mut stories: HashMap<&str, HashMap<String, (Vec<docx_edit::StorySegment>, Option<ListKind>)>> = HashMap::new();
        let mut copied = Vec::new();
        for (index, paragraph) in outline.0.iter().enumerate().take(last + 1).skip(first) {
            if !stories.contains_key(paragraph.story.as_str()) {
                stories.insert(&paragraph.story, story_paragraphs(self.engine.doc(), &paragraph.story)?);
            }
            let Some((segments, list)) = stories[paragraph.story.as_str()].get(&paragraph.para) else { continue };
            let start = if index == first { from.offset } else { 0 };
            let end = if index == last { to.offset } else { u32::MAX };
            copied.push(ClipParagraph { pieces: pieces_between(segments, start, end), list: *list });
        }
        Ok(copied)
    }

    pub fn cut(&mut self) -> Result<Vec<ClipParagraph>, String> {
        let copied = self.copy()?;
        if !copied.is_empty() {
            self.take_selection()?;
        }
        Ok(copied)
    }

    pub fn paste(&mut self, paragraphs: Vec<ClipParagraph>, exact: bool) -> Result<(), String> {
        let mut at = self.take_selection()?;
        self.flush()?;
        self.history.add_undo_barrier();
        let doc = self.engine.doc();
        let ctx = edit_ctx();
        let caret = if exact { Attrs::new() } else { caret_attrs(doc, &at)? };
        let mut lists = Vec::new();
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if index > 0 {
                let position = doc.locate(&at).map_err(|e| e.to_string())?;
                let split = doc.split_paragraph(&ctx, position, None).map_err(|e| e.to_string())?;
                at = Loc { para: split.second_para_id, offset: 0, ..at };
            }
            for piece in &paragraph.pieces {
                let position = doc.locate(&at).map_err(|e| e.to_string())?;
                match piece {
                    Piece::Break => {
                        doc.insert_hard_break(&ctx, position).map_err(|e| e.to_string())?;
                        at.offset += 1;
                    }
                    Piece::Text(text, overlay) => {
                        let mut attrs = caret.clone();
                        attrs.extend(overlay.iter().map(|(key, value)| (key.clone(), value.clone())));
                        let link = attrs.remove("hyperlink");
                        let length = text.encode_utf16().count() as u32;
                        let range = StoryRange::new(at.story.clone(), position.index, position.index);
                        doc.replace_range_rich(&ctx, range, &[RichRun { text: text.clone(), attrs }]).map_err(|e| e.to_string())?;
                        if let Some(link) = link {
                            let range = StoryRange::new(at.story.clone(), position.index, position.index + length);
                            doc.set_hyperlink(&ctx, range, Some(link)).map_err(|e| e.to_string())?;
                        }
                        at.offset += length;
                    }
                }
            }
            if let Some(kind) = paragraph.list {
                lists.push((at.para.clone(), kind));
            }
        }
        for (para, kind) in lists {
            let attrs = doc.ensure_list_definition(&ctx, &at.story, &para, kind).map_err(|e| e.to_string())?;
            let mut other: BTreeMap<String, Option<Any>> = attrs.into_iter().map(|(key, value)| (key, Some(value))).collect();
            other.insert("hangingIndent".to_owned(), Some(Any::Bool(true)));
            let delta = ParaAttrDelta { other, ..ParaAttrDelta::default() };
            doc.set_paragraph_attrs(&ctx, &ParaSelector::One(para), &delta).map_err(|e| e.to_string())?;
        }
        self.change = Some(Change::Edited);
        self.relayout()?;
        self.put(at);
        Ok(())
    }

    fn merge(&mut self, para: &str, direction: MergeDirection) -> Result<(), String> {
        self.flush()?;
        self.history.add_undo_barrier();
        let Ok(receipt) = self
            .engine
            .doc()
            .merge_paragraphs(&edit_ctx(), para, direction)
        else {
            return Ok(());
        };
        self.change = Some(Change::Edited);
        self.relayout()?;
        if let Some(range) = receipt.range {
            let lead = self.layout.outline.find(&range.start).map_or(0, |index| self.layout.outline.0[index].lead);
            self.put(Loc { offset: range.start.offset.saturating_sub(lead), ..range.start });
        }
        Ok(())
    }

    fn locate(&self, at: &Loc) -> Result<Position, String> {
        let lead = self.layout.outline.find(at).map_or(0, |index| self.layout.outline.0[index].lead);
        self.engine.doc().locate(&Loc { offset: at.offset + lead, ..at.clone() }).map_err(|e| e.to_string())
    }

    fn take_selection(&mut self) -> Result<Loc, String> {
        let (anchor, head) = self.selection.clone().ok_or("there is no caret")?;
        if anchor == head {
            return Ok(head);
        }
        let (from, to) = match self.layout.order(&anchor, &head).is_le() {
            true => (anchor, head),
            false => (head, anchor),
        };
        self.delete(&from, &to)?;
        self.put(from.clone());
        Ok(from)
    }

    fn put(&mut self, at: Loc) {
        self.selection = Some((at.clone(), at));
    }

    pub fn depth(&self) -> usize {
        self.history.undo_depth() + usize::from(self.has_pending())
    }

    pub fn take_change(&mut self) -> Option<Change> {
        self.change.take()
    }

    fn relayout(&mut self) -> Result<(), String> {
        let epoch = self.engine.resident_caret_snapshot(None)?.frame_epoch;
        self.engine.apply_and_layout(BODY, epoch)?;
        self.snapshot()
    }

    fn relayout_with_new_faces(&mut self) -> Result<(), String> {
        let chains = font_chains(&self.engine.layout_font_requirements_json(&self.request.to_string())?)?;
        if chains == self.chains {
            return self.relayout();
        }
        self.request["measurement"]["fontChains"] = json!(chains);
        self.measurement = serde_json::from_value(self.request["measurement"].clone()).map_err(|e| e.to_string())?;
        self.chains = chains;
        let epoch = self.engine.resident_caret_snapshot(None)?.frame_epoch;
        self.engine.layout_document_with_regions_retained(&self.request.to_string())?;
        self.engine.build_display_list_frame(&display_extras(&self.engine, &self.chains)?, epoch)?;
        self.snapshot()
    }

    fn snapshot(&mut self) -> Result<(), String> {
        self.layout = snapshot(&self.engine)?;
        self.mirror = None;
        self.patch = None;
        Ok(())
    }

    pub fn flushed(&mut self) -> Result<(&docx_edit::EditingDoc, &[u8]), String> {
        self.flush()?;
        self.change = None;
        Ok((self.engine.doc(), &self.source))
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
        if self.mirror.is_none() {
            self.mirror = mirror(&self.engine).ok();
        }
        self.patch = self.start_patch(para);
        self.patch.is_some()
    }

    fn start_patch(&self, para: &str) -> Option<Patch> {
        let mirror = self.mirror.as_ref()?;
        let key = mirror.paragraphs.get(para)?;
        let mut found = mirror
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
        let entry = &mirror.measured[mirror.blocks[key]];
        let Ok(BlockExtent::Paragraph(extent)) = serde_json::from_str(entry.measure.get()) else {
            return None;
        };
        if value["toLine"].as_u64()? != extent.lines.len() as u64 {
            return None;
        }
        let lines_height = extent.lines.iter().map(|line| line.line_height).sum();
        Some(Patch {
            para: para.to_owned(),
            key: key.clone(),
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
        let mirror = self.mirror.as_ref().ok_or("no mirror")?;
        patch.delta += step;
        let page = &mirror.pages[patch.page];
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
                let index = *mirror
                    .blocks
                    .get(&key)
                    .ok_or("fragment has no block")?;
                let entry = &mirror.measured[index];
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
            mirror.options.get(),
            mirror.page_size,
            mirror.page_gap,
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

        let ours = |primitive: &Primitive| {
            para_id(primitive) == Some(patch.para.as_str())
                || attrs(primitive).block_key.as_deref() == Some(patch.key.as_str())
        };
        let shown = &mut self.layout.list.pages[patch.page];
        let body = shown.watermark_primitive_count.unwrap_or(0);
        let first = shown.primitives[body..]
            .iter()
            .position(|primitive| ours(primitive))
            .ok_or("the edited paragraph is not on its page")?
            + body;
        let end = if reflow {
            shown.primitives.len()
        } else {
            first
                + shown.primitives[first..]
                    .iter()
                    .take_while(|primitive| ours(primitive))
                    .count()
        };
        shift_primitives(&mut shown.primitives[end..], step);
        shown.primitives.splice(first..end, rebuilt);
        for later in &mut self.layout.list.pages[patch.page + 1..] {
            let body = later.watermark_primitive_count.unwrap_or(0);
            shift_primitives(&mut later.primitives[body..], step);
        }
        patch.shown_height = height;
        Ok(())
    }
}

fn snapshot(engine: &EngineSession) -> Result<Layout, String> {
    let list = engine
        .with_display_list(Clone::clone)
        .ok_or("the display list is not built")?;
    let doc = engine.doc();
    let GeometryRead::Value(stories) = doc.geometry_position_outline(BODY) else {
        return Err("the position outline is unavailable".to_owned());
    };
    let mut paragraphs = Vec::new();
    for (story, outline) in stories {
        let mut texts = story_texts(doc, &story)?;
        paragraphs.extend(outline.paragraphs.into_iter().map(|paragraph| {
            let Read { text, lead, marks, look } = texts.remove(&paragraph.para_id).unwrap_or_default();
            Paragraph {
                story: story.clone(),
                text,
                lead,
                marks,
                look,
                para: paragraph.para_id,
                start: outline.content_start + paragraph.display_start,
                length: paragraph.length,
                controls: paragraph.controls,
            }
        }));
    }
    paragraphs.sort_by_key(|paragraph| paragraph.start);
    Ok(Layout {
        list,
        outline: Outline(paragraphs),
    })
}

fn edit_ctx() -> EditCtx {
    static AUTHOR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let author = AUTHOR.get_or_init(|| Some(display_name()).filter(|name| !name.trim().is_empty()).unwrap_or_else(|| "Offlet".to_owned()));
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    EditCtx::local(author.as_str(), iso_time(seconds))
}

fn display_name() -> String {
    use windows_sys::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    let mut name = [0u16; 256];
    let mut length = name.len() as u32;
    if !unsafe { GetUserNameExW(NameDisplay, name.as_mut_ptr(), &mut length) } {
        return String::new();
    }
    String::from_utf16_lossy(&name[..length as usize])
}

fn iso_time(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let era_day = days + 719_468;
    let era = era_day.div_euclid(146_097);
    let day_of_era = era_day.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

fn changed_at(before: &Outline, after: &Outline) -> Option<Loc> {
    let differs = before.0.iter().zip(&after.0).position(|(old, new)| old.para != new.para || old.text != new.text);
    let index = match differs {
        Some(index) => index,
        None if before.0.len() == after.0.len() => return None,
        None => before.0.len().min(after.0.len()),
    };
    let paragraph = after.0.get(index).or_else(|| after.0.last())?;
    let old = before.0.get(index).map_or(&[][..], |old| &old.text[..]);
    let same = old
        .iter()
        .zip(&paragraph.text)
        .take_while(|(a, b)| a == b)
        .count();
    let grown = match before.0.len() == after.0.len() {
        true => paragraph.text.len().saturating_sub(old.len()),
        false => 0,
    };
    Some(paragraph.loc((same + grown).min(paragraph.text.len()) as u64))
}

fn mirror(engine: &EngineSession) -> Result<Mirror, String> {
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
        paragraph_blocks.insert(block.para_id.unwrap_or_else(|| key.clone()), key.clone());
        blocks.entry(key).or_insert(index);
    }
    let mut layout: Value =
        serde_json::from_str(&engine.retained_layout_json()?).map_err(|e| e.to_string())?;
    let mut layout = layout["layout"].take();
    let Value::Array(pages) = layout["pages"].take() else {
        return Err("the layout has no pages".to_owned());
    };
    Ok(Mirror {
        measured: kernel.measured,
        blocks,
        paragraphs: paragraph_blocks,
        options: kernel.options,
        page_size: layout["pageSize"].clone(),
        page_gap: layout["pageGap"].clone(),
        pages,
    })
}

#[derive(Default)]
struct Read {
    text: Vec<u16>,
    lead: u32,
    marks: Vec<(u32, Marks)>,
    look: formatting::Look,
}

fn story_texts(doc: &EditingDoc, story: &str) -> Result<HashMap<String, Read>, String> {
    let mut texts = HashMap::new();
    let mut read = Read::default();
    for segment in doc.story_segments(story).map_err(|e| e.to_string())? {
        let start = read.text.len() as u32;
        match segment.content {
            SegmentContent::Text(value) => read.text.extend(value.encode_utf16()),
            SegmentContent::OtherEmbed { kind, .. } if matches!(&*kind, "table" | "sdt") => {
                read.lead += 1;
                continue;
            }
            SegmentContent::OtherEmbed { .. } => read.text.push(OBJECT),
            SegmentContent::Pilcrow(properties) => {
                read.marks.push((start, formatting::marks(&segment.attributes)));
                read.look = formatting::look(&properties.values);
                texts.insert(properties.para_id, std::mem::take(&mut read));
                continue;
            }
        }
        read.marks.push((start, formatting::marks(&segment.attributes)));
    }
    Ok(texts)
}

type StoryParagraphs = HashMap<String, (Vec<docx_edit::StorySegment>, Option<ListKind>)>;

fn story_paragraphs(doc: &EditingDoc, story: &str) -> Result<StoryParagraphs, String> {
    let mut paragraphs = HashMap::new();
    let mut segments = Vec::new();
    for segment in doc.story_segments(story).map_err(|e| e.to_string())? {
        match &segment.content {
            SegmentContent::Pilcrow(properties) => {
                let values = &properties.values;
                let list = match (values.get("listIsBullet"), values.get("listMarker")) {
                    (Some(Any::Bool(true)), _) => Some(ListKind::Bullet),
                    (_, Some(Any::String(_))) => Some(ListKind::Numbered),
                    _ => None,
                };
                paragraphs.insert(properties.para_id.clone(), (std::mem::take(&mut segments), list));
            }
            SegmentContent::OtherEmbed { kind, .. } if matches!(&**kind, "table" | "sdt") => {}
            _ => segments.push(segment),
        }
    }
    Ok(paragraphs)
}

fn pieces_between(segments: &[docx_edit::StorySegment], start: u32, end: u32) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut at = 0;
    for segment in segments {
        let length = match &segment.content {
            SegmentContent::Text(text) => text.encode_utf16().count() as u32,
            _ => 1,
        };
        let (from, to) = (start.max(at), end.min(at + length));
        if from < to && !segment.attributes.contains_key("del") {
            match &segment.content {
                SegmentContent::Text(text) => {
                    let units: Vec<u16> = text.encode_utf16().collect();
                    let text = String::from_utf16_lossy(&units[(from - at) as usize..(to - at) as usize]);
                    let attrs = segment.attributes.iter().filter(|(key, _)| !key.starts_with('_') && *key != "ins").map(|(key, value)| (key.clone(), value.clone())).collect();
                    pieces.push(Piece::Text(text, attrs));
                }
                SegmentContent::OtherEmbed { kind, .. } if kind == "break" => pieces.push(Piece::Break),
                _ => {}
            }
        }
        at += length;
    }
    pieces
}

fn caret_attrs(doc: &EditingDoc, at: &Loc) -> Result<Attrs, String> {
    let paragraphs = story_paragraphs(doc, &at.story)?;
    let Some((segments, _)) = paragraphs.get(&at.para) else { return Ok(Attrs::new()) };
    let mut offset = 0;
    let mut found = None;
    for segment in segments {
        let length = match &segment.content {
            SegmentContent::Text(text) => {
                if found.is_none() || offset < at.offset {
                    found = Some(&segment.attributes);
                }
                text.encode_utf16().count() as u32
            }
            _ => 1,
        };
        offset += length;
        if found.is_some() && offset >= at.offset {
            break;
        }
    }
    let Some(found) = found else { return Ok(Attrs::new()) };
    let linked = found.contains_key("hyperlink");
    let from_link = |value: &Any| matches!(value, Any::Map(map) if map.contains_key("inheritedHyperlink"));
    Ok(found
        .iter()
        .filter(|(key, value)| {
            !key.starts_with('_')
                && !matches!(key.as_str(), "ins" | "del" | "hyperlink")
                && !(linked && (*key == "runStyle" || from_link(value)))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

impl Layout {
    pub fn pages(&self) -> &[DisplayPage] {
        &self.list.pages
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

    pub fn caret_after(&self, at: &Loc) -> Option<CaretRect> {
        let before = Loc {
            offset: at.offset.checked_sub(1)?,
            ..at.clone()
        };
        let rect = self.range_rects(&before, at).pop()?;
        Some(CaretRect {
            page_index: rect.page_index,
            x: rect.x + rect.width,
            y: rect.y,
            height: rect.height,
        })
    }

    pub fn range_rects(&self, from: &Loc, to: &Loc) -> Vec<RangeRect> {
        match (self.outline.pos(from), self.outline.pos(to)) {
            (Some(from), Some(to)) => hit::range_rects(&self.list, from.min(to), from.max(to)),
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

    pub fn first(&self) -> Option<Loc> {
        Some(self.outline.0.first()?.loc(0))
    }

    pub fn last(&self) -> Option<Loc> {
        let paragraph = self.outline.0.last()?;
        Some(paragraph.loc(paragraph.text.len() as u64))
    }

    pub fn step(&self, at: &Loc, forward: bool, by_word: bool) -> Option<Loc> {
        let index = self.outline.find(at)?;
        let paragraph = &self.outline.0[index];
        let text = &paragraph.text;
        let offset = (at.offset as usize).min(text.len());
        let moved = match (forward, by_word) {
            _ if forward && offset == text.len() || !forward && offset == 0 => None,
            (true, true) => Some(word_end(text, offset)),
            (true, false) => Some(next_boundary(text, offset)),
            (false, true) => Some(word_start(text, offset)),
            (false, false) => Some(previous_boundary(text, offset)),
        };
        match moved {
            Some(offset) => Some(paragraph.loc(offset as u64)),
            None if forward => Some(self.outline.0.get(index + 1)?.loc(0)),
            None => {
                let previous = &self.outline.0[index.checked_sub(1)?];
                Some(previous.loc(previous.text.len() as u64))
            }
        }
    }

    pub fn line_edge(&self, at: &Loc, upstream: bool, end: bool) -> Option<Loc> {
        let pos = self.outline.pos(at)?;
        let caret = if upstream { self.caret_after(at) } else { None }.or_else(|| self.caret(at))?;
        let page = self.list.pages.get(caret.page_index)?;
        let runs: Vec<&GlyphRunPrimitive> = page.primitives
            [page.watermark_primitive_count.unwrap_or(0)..]
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::GlyphRun(run) => Some(run),
                _ => None,
            })
            .collect();
        let baseline = caret.y + caret.height;
        let distance = |run: &GlyphRunPrimitive| {
            run.glyphs
                .first()
                .map_or(f64::MAX, |glyph| (glyph.y - baseline).abs())
        };
        let line = runs
            .iter()
            .filter(|run| {
                run.attrs.doc_start.is_some_and(|start| start <= pos)
                    && run.attrs.doc_end.is_some_and(|end| pos <= end)
            })
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map(|run| (run.attrs.fragment_doc_start, run.attrs.line_index))?;
        let on_line = runs
            .iter()
            .filter(|run| (run.attrs.fragment_doc_start, run.attrs.line_index) == line);
        let edge = if end {
            on_line.filter_map(|run| run.attrs.doc_end).max()?
        } else {
            on_line.filter_map(|run| run.attrs.doc_start).min()?
        };
        self.outline.loc(edge)
    }

    pub fn order(&self, a: &Loc, b: &Loc) -> std::cmp::Ordering {
        self.outline.pos(a).cmp(&self.outline.pos(b))
    }

    pub fn is_paragraph_end(&self, at: &Loc) -> bool {
        self.outline
            .find(at)
            .is_some_and(|index| at.offset as usize >= self.outline.0[index].text.len())
    }
}

fn next_boundary(text: &[u16], offset: usize) -> usize {
    clusters(text)
        .into_iter()
        .map(|(start, _)| start)
        .find(|&start| start > offset)
        .unwrap_or(text.len())
}

fn previous_boundary(text: &[u16], offset: usize) -> usize {
    clusters(text)
        .into_iter()
        .map(|(start, _)| start)
        .take_while(|&start| start < offset)
        .last()
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Space,
    Word,
    Mark,
}

fn clusters(text: &[u16]) -> Vec<(usize, Class)> {
    let mut units = 0;
    String::from_utf16_lossy(text)
        .graphemes(true)
        .map(|grapheme| {
            let start = units;
            units += grapheme.encode_utf16().count();
            let class = match grapheme.chars().next() {
                Some(c) if c.is_whitespace() => Class::Space,
                Some(c) if c.is_alphanumeric() => Class::Word,
                _ => Class::Mark,
            };
            (start, class)
        })
        .collect()
}

fn word_end(text: &[u16], offset: usize) -> usize {
    let clusters = clusters(text);
    let mut at = clusters.partition_point(|(start, _)| *start < offset);
    let first = clusters.get(at).map(|(_, class)| *class);
    if first != Some(Class::Space) {
        while clusters.get(at).is_some_and(|(_, class)| Some(*class) == first) {
            at += 1;
        }
    }
    while clusters.get(at).is_some_and(|(_, class)| *class == Class::Space) {
        at += 1;
    }
    clusters.get(at).map_or(text.len(), |(start, _)| *start)
}

fn word_start(text: &[u16], offset: usize) -> usize {
    let clusters = clusters(text);
    let mut at = clusters.partition_point(|(start, _)| *start < offset);
    while at > 0 && clusters[at - 1].1 == Class::Space {
        at -= 1;
    }
    if at > 0 {
        let last = clusters[at - 1].1;
        while at > 0 && clusters[at - 1].1 == last {
            at -= 1;
        }
    }
    clusters.get(at).map_or(text.len(), |(start, _)| *start)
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

    fn splice(&mut self, loc: &Loc, delta: i64, removed: u32, inserted: &str) {
        let Some(index) = self.find(loc) else { return };
        let paragraph = &mut self.0[index];
        let start = paragraph.start;
        paragraph.length = paragraph.length.saturating_add_signed(delta);
        let from = (loc.offset as usize).min(paragraph.text.len());
        let to = (from + removed as usize).min(paragraph.text.len());
        let added = inserted.encode_utf16().count() as u32;
        paragraph.shift_marks(from as u32, (to - from) as u32, added);
        paragraph.text.splice(from..to, inserted.encode_utf16());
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
    attrs(primitive).para_id.as_deref()
}

pub fn attrs(primitive: &Primitive) -> &docx_layout::display_list::DocAttrs {
    match primitive {
        Primitive::Text(p) => &p.attrs,
        Primitive::GlyphRun(p) => &p.attrs,
        Primitive::Rect(p) => &p.attrs,
        Primitive::Line(p) => &p.attrs,
        Primitive::Image(p) => &p.attrs,
        Primitive::Shape(p) => &p.attrs,
        Primitive::Decoration(p) => &p.attrs,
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

fn display_extras(engine: &EngineSession, chains: &BTreeMap<String, Vec<u32>>) -> Result<String, String> {
    let mut extras = json!({ "fontChains": chains });
    if let Some(headers_footers) = engine.retained_headers_footers_json()? {
        extras["headersFooters"] = serde_json::from_str(&headers_footers).map_err(|e| e.to_string())?;
    }
    Ok(extras.to_string())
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
    use docx_edit::{ListKind, Loc};
    use docx_layout::display_list::{DisplayPage, Primitive};
    use docx_layout::hit::VerticalDirection;

    use super::{Change, ClipParagraph, Engine, Piece, iso_time};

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
        docx_with_ids(pages, true)
    }

    fn docx_with_ids(pages: &[Vec<String>], ids: bool) -> Vec<u8> {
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
                let id = if ids {
                    format!(r#" w14:paraId="{}""#, para(index))
                } else {
                    String::new()
                };
                body.push_str(&format!(
                    r#"<w:p{id}>{break_before}<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
                ));
            }
        }
        crate::docx::sample::docx(&body)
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
        engine
            .layout()
            .pages()
            .iter()
            .flat_map(|page| &page.primitives)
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
        engine.layout().pages().to_vec()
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
        let o = engine.layout().pages()[0]
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::GlyphRun(run)
                    if run.attrs.para_id.as_deref() == Some(para(2).as_str())
                        && run.text == "o"
                        && engine.layout().hit(0, run.glyphs[0].x + 1.0, run.glyphs[0].y - 3.0)
                            == Some(at(2, 14)) =>
                {
                    Some(run.glyphs[0].clone())
                }
                _ => None,
            })
            .expect("the typed o, hit at offset 14");
        let caret = engine.layout().caret(&at(2, 15)).unwrap();
        assert_eq!(caret.page_index, 0);
        assert!(
            (caret.x - (o.x + o.advance)).abs() < 0.5,
            "caret {caret:?} after {o:?}"
        );
        let before = engine.layout().caret(&at(2, 10)).unwrap();
        let rects = engine.layout().range_rects(&at(2, 10), &at(2, 15));
        assert_eq!(rects.len(), 1, "{rects:?}");
        assert!(
            (rects[0].x - before.x).abs() < 0.5
                && (rects[0].x + rects[0].width - caret.x).abs() < 0.5,
            "{rects:?} from {before:?} to {caret:?}"
        );
        let (below, _) = engine
            .layout()
            .vertical_move(&at(2, 15), VerticalDirection::Down, None)
            .unwrap();
        let below = engine.layout().caret(&below).unwrap();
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
    fn typing_in_a_file_without_paragraph_ids_waits_for_the_flush_and_matches_it() {
        let mut engine = Engine::open(&docx_with_ids(&[vec![sentence(0, 40), sentence(1, 25)]], false)).unwrap();
        let second = engine.layout().outline.0[1].loc(4);

        type_text(&mut engine, &second, "abc");

        assert!(engine.has_pending());
        let patched = pages(&engine);
        engine.flush().unwrap();
        assert!(patched == pages(&engine), "the patched pages differ from the full relayout");
    }

    #[test]
    fn typing_across_a_page_break_flows_onto_the_next_page() {
        let paragraphs: Vec<String> = (0..60).map(|seed| sentence(seed, 18)).collect();
        let mut engine = Engine::open(&docx(&[paragraphs.clone()])).unwrap();
        let last_on_first_page = (1..=paragraphs.len())
            .rev()
            .find(|&index| engine.layout().caret(&at(index, 0)).unwrap().page_index == 0)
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
            .layout()
            .caret(&at(last_on_first_page, end + typed.len() as u32))
            .unwrap();
        assert_eq!(caret.page_index, 1, "the typed end flowed onto page 2");
        assert_eq!(
            engine
                .layout()
                .caret(&at(last_on_first_page + 1, 0))
                .unwrap()
                .page_index,
            1
        );
    }

    #[test]
    fn undo_steps_back_through_each_edit_to_the_opened_text_and_redo_returns() {
        let mut engine = Engine::open(&docx(&[vec!["First".to_owned(), "Second".to_owned()]])).unwrap();
        let shown = |engine: &Engine| (shown_text(engine, 1), shown_text(engine, 2));
        assert_eq!(engine.depth(), 0);

        type_text(&mut engine, &at(1, 5), " typed");
        assert_eq!(engine.take_change(), Some(Change::Edited));
        assert_eq!(engine.depth(), 1);
        engine.flush().unwrap();
        engine.delete(&at(1, 3), &at(2, 2)).unwrap();
        assert_eq!(engine.depth(), 2);
        assert_eq!(shown(&engine), ("Fircond".to_owned(), String::new()));

        assert!(engine.undo(false).unwrap());
        assert_eq!(engine.take_change(), Some(Change::Stepped));
        assert_eq!(shown(&engine), ("First typed".to_owned(), "Second".to_owned()));
        assert_eq!(engine.depth(), 1);
        assert!(engine.undo(false).unwrap());
        assert_eq!(shown(&engine), ("First".to_owned(), "Second".to_owned()));
        assert_eq!(engine.depth(), 0);
        assert!(!engine.undo(false).unwrap());

        assert!(engine.undo(true).unwrap());
        assert_eq!(shown(&engine), ("First typed".to_owned(), "Second".to_owned()));
        assert_eq!(engine.depth(), 1);
    }

    fn paragraphs(engine: &mut Engine) -> Vec<String> {
        engine.flush().unwrap();
        engine.layout().outline.0.iter().map(|paragraph| String::from_utf16_lossy(&paragraph.text)).collect()
    }

    fn caret(engine: &Engine) -> Loc {
        let (anchor, head) = engine.selection().unwrap().clone();
        assert_eq!(anchor, head);
        head
    }

    #[test]
    fn typing_keys_edit_at_the_caret_and_across_paragraphs() {
        let mut engine = Engine::open(&docx(&[vec!["Hello world".to_owned(), "Second".to_owned()]])).unwrap();

        engine.select(at(1, 11), at(1, 6));
        engine.type_text(0, "Vie").unwrap();
        engine.type_text(1, "ê").unwrap();
        assert_eq!(paragraphs(&mut engine), ["Hello Viê", "Second"]);
        assert_eq!(caret(&engine), at(1, 9));

        engine.select(at(1, 5), at(1, 5));
        engine.enter().unwrap();
        assert_eq!(paragraphs(&mut engine), ["Hello", " Viê", "Second"]);
        let second = caret(&engine);
        assert_eq!((second.offset, second.para == para(1)), (0, false));
        engine.type_text(0, ",").unwrap();
        assert_eq!(paragraphs(&mut engine), ["Hello", ", Viê", "Second"]);

        engine.select(Loc { offset: 0, ..second.clone() }, Loc { offset: 0, ..second });
        engine.backspace(false).unwrap();
        assert_eq!(paragraphs(&mut engine), ["Hello, Viê", "Second"]);
        assert_eq!(caret(&engine), at(1, 5));

        engine.delete_forward(false).unwrap();
        engine.backspace(false).unwrap();
        assert_eq!(paragraphs(&mut engine), ["Hell Viê", "Second"]);

        engine.select(at(1, 4), at(2, 3));
        engine.type_text(0, "X").unwrap();
        assert_eq!(paragraphs(&mut engine), ["HellXond"]);
        assert_eq!(caret(&engine), at(1, 5));

        while engine.undo(false).unwrap() {}
        assert_eq!(paragraphs(&mut engine), ["Hello world", "Second"]);
        assert_eq!(engine.depth(), 0);
        let back = caret(&engine);
        assert!(engine.layout().caret(&back).is_some(), "{back:?}");
    }

    fn formatted() -> Engine {
        let body = r#"<w:p w14:paraId="10000001"><w:r><w:t xml:space="preserve">Alpha </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>beta</w:t></w:r><w:r><w:t xml:space="preserve"> gamma</w:t></w:r></w:p><w:p w14:paraId="10000002"><w:r><w:t>Second</w:t></w:r></w:p>"#;
        Engine::open(&crate::docx::sample::docx(body)).unwrap()
    }

    fn with(engine: &Engine, key: &str) -> Vec<String> {
        engine
            .engine
            .doc()
            .story_segments("body")
            .unwrap()
            .into_iter()
            .filter_map(|segment| match segment.content {
                docx_edit::SegmentContent::Text(text) if segment.attributes.get(key).is_some_and(|value| *value != yrs::Any::Bool(false)) => Some(text),
                _ => None,
            })
            .collect()
    }

    fn texts(copied: &[ClipParagraph]) -> Vec<String> {
        copied
            .iter()
            .map(|paragraph| {
                paragraph
                    .pieces
                    .iter()
                    .map(|piece| match piece {
                        Piece::Text(text, _) => text.as_str(),
                        Piece::Break => "\n",
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn copied_paragraphs_paste_with_their_formatting_and_undo_in_one_step() {
        let mut engine = formatted();
        engine.select(at(2, 3), at(1, 3));

        let copied = engine.copy().unwrap();
        assert_eq!(texts(&copied), ["ha beta gamma", "Sec"]);
        engine.select(at(2, 6), at(2, 6));
        engine.paste(copied, true).unwrap();

        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "Secondha beta gamma", "Sec"]);
        assert_eq!(with(&engine, "bold"), ["beta", "beta"]);
        assert_eq!(caret(&engine).offset, 3);
        assert!(engine.undo(false).unwrap());
        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "Second"]);
    }

    #[test]
    fn cut_removes_the_selection_and_undo_brings_it_back() {
        let mut engine = formatted();
        engine.select(at(1, 0), at(1, 8));

        assert_eq!(texts(&engine.cut().unwrap()), ["Alpha be"]);
        assert_eq!(paragraphs(&mut engine), ["ta gamma", "Second"]);
        assert_eq!(caret(&engine), at(1, 0));
        assert!(engine.undo(false).unwrap());
        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "Second"]);
    }

    #[test]
    fn pasted_text_takes_the_formatting_at_the_caret() {
        let mut engine = formatted();
        engine.select(at(1, 8), at(1, 8));

        engine.paste(crate::docx::clipboard::from_text("X\r\nY"), false).unwrap();

        assert_eq!(paragraphs(&mut engine), ["Alpha beX", "Yta gamma", "Second"]);
        assert_eq!(with(&engine, "bold"), ["beX", "Yta"]);
        assert!(engine.undo(false).unwrap());
        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "Second"]);
    }

    #[test]
    fn pasted_html_brings_bold_links_and_lists() {
        let mut engine = formatted();
        engine.select(at(2, 6), at(2, 6));

        let html = r#"<p><b>Big</b> <a href="https://example.com/">site</a></p><ul><li>one</li><li>two</li></ul>"#;
        engine.paste(crate::docx::clipboard::from_html(html), false).unwrap();

        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "SecondBig site", "one", "two"]);
        assert_eq!(with(&engine, "bold"), ["beta", "Big"]);
        assert_eq!(with(&engine, "hyperlink"), ["site"]);
        engine.select(at(1, 0), engine.layout().last().unwrap());
        let lists: Vec<_> = engine.copy().unwrap().iter().map(|paragraph| paragraph.list).collect();
        assert_eq!(lists, [None, None, Some(ListKind::Bullet), Some(ListKind::Bullet)]);
    }

    #[test]
    fn shift_enter_breaks_the_line_inside_the_paragraph() {
        let mut engine = formatted();
        engine.select(at(1, 5), at(1, 5));

        engine.line_break().unwrap();

        assert_eq!(caret(&engine), at(1, 6));
        let caret_rect = engine.layout().caret(&at(1, 6)).unwrap();
        assert!(caret_rect.y > engine.layout().caret(&at(1, 0)).unwrap().y);
        engine.select(at(1, 0), at(1, 17));
        assert_eq!(texts(&engine.copy().unwrap()), ["Alpha\n beta gamma"]);
        assert!(engine.undo(false).unwrap());
        assert_eq!(paragraphs(&mut engine), ["Alpha beta gamma", "Second"]);
    }

    #[test]
    fn edit_times_are_written_as_utc_iso_dates() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_time(1_796_860_799), "2026-12-09T23:59:59Z");
    }

    #[test]
    fn home_and_end_stay_on_the_caret_line() {
        let engine = Engine::open(&docx_with_ids(&[vec![sentence(3, 60)]], false)).unwrap();
        let layout = engine.layout();
        let at = |offset| Loc {
            offset,
            ..layout.first().unwrap()
        };
        let middle = at(120);
        let line = layout.caret(&middle).unwrap().y;

        let home = layout.line_edge(&middle, false, false).unwrap();
        let end = layout.line_edge(&middle, false, true).unwrap();

        assert!(home.offset < 120 && 120 < end.offset, "{home:?} {end:?}");
        assert_eq!(layout.caret(&home).unwrap().y, line);
        assert_eq!(layout.caret_after(&end).unwrap().y, line);
        assert!(layout.caret(&at(home.offset - 1)).unwrap().y < line);
        assert!(layout.caret(&at(end.offset + 1)).unwrap().y > line);
        assert_eq!(layout.line_edge(&end, true, false), Some(home));
    }

    #[test]
    fn a_paragraph_after_a_table_reaches_its_last_character() {
        let cell = "<w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc>";
        let table = format!("<w:tbl><w:tblGrid><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr>{cell}</w:tr></w:tbl>");
        let after = "<w:p><w:r><w:t>After the table</w:t></w:r></w:p>";
        let engine = Engine::open(&crate::docx::sample::docx(&format!("{table}{after}"))).unwrap();
        let layout = engine.layout();
        let last = layout.last().unwrap();

        assert_eq!(last.offset, 15);
        assert!(layout.caret(&last).is_some());
        assert_eq!(layout.line_edge(&last, false, false).map(|home| home.offset), Some(0));
    }

    #[test]
    fn typing_and_merging_after_a_table_land_at_the_caret() {
        let cell = "<w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc>";
        let table = format!("<w:tbl><w:tblGrid><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr>{cell}</w:tr></w:tbl>");
        let paragraphs_xml = "<w:p><w:r><w:t>After the table.</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>";
        let mut engine = Engine::open(&crate::docx::sample::docx(&format!("{table}{paragraphs_xml}"))).unwrap();
        let last = engine.layout().outline.0.len() - 1;
        let after = engine.layout().outline.0[last - 1].loc(15);
        let next = engine.layout().outline.0[last].loc(0);

        engine.select(after.clone(), after.clone());
        engine.type_text(0, " Typed").unwrap();
        engine.select(next.clone(), next);
        engine.backspace(false).unwrap();

        assert_eq!(&paragraphs(&mut engine)[last - 1..], ["After the table Typed.Next"]);
        assert_eq!(caret(&engine), Loc { offset: 22, ..after });
    }

    #[test]
    fn arrows_step_by_grapheme_and_word_and_cross_paragraphs() {
        let first = "Cafe\u{301} brave, new world";
        let engine = Engine::open(&docx(&[vec![first.to_owned(), "Second".to_owned()]])).unwrap();
        let layout = engine.layout();
        let end = first.encode_utf16().count() as u32;
        let step = |at: Loc, forward, word| layout.step(&at, forward, word).unwrap();

        assert_eq!(step(at(1, 0), true, false), at(1, 1));
        assert_eq!(step(at(1, 3), true, false), at(1, 5));
        assert_eq!(step(at(1, 5), false, false), at(1, 3));
        assert_eq!(step(at(1, 0), true, true), at(1, 6));
        assert_eq!(step(at(1, 6), true, true), at(1, 11));
        assert_eq!(step(at(1, 11), true, true), at(1, 13));
        assert_eq!(step(at(1, 15), false, true), at(1, 13));
        assert_eq!(step(at(1, end), true, false), at(2, 0));
        assert_eq!(step(at(2, 0), false, true), at(1, end));
        assert_eq!(layout.step(&at(2, 6), true, false), None);
        assert_eq!(layout.first(), Some(at(1, 0)));
        assert_eq!(layout.last(), Some(at(2, 6)));
    }
}
