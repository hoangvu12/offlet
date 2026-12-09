use std::collections::BTreeMap;
use std::rc::Rc;

use docx_edit::{SegmentContent, StorySegment};
use docx_parse::inline::{Hyperlink, HyperlinkType, InlineNode, Run, RunContent, RunType};
use docx_parse::paragraph::{
    CommentRange, Paragraph, ParagraphContent, TrackedChangeInfo, TrackedInline,
};
use serde_json::{Map, Value, json};

use super::formatting::{self, Attrs};

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Char(char),
    Embed { kind: String, payload: Attrs },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub item: Item,
    pub attrs: Rc<Attrs>,
}

#[derive(Clone, Debug)]
pub struct StoryParagraph {
    pub key: String,
    pub leading: Vec<(String, Attrs)>,
    pub units: Vec<Unit>,
    pub mark: Attrs,
}

fn json(value: &yrs::Any) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn attrs_of(map: &BTreeMap<String, yrs::Any>) -> Attrs {
    map.iter()
        .map(|(key, value)| (key.clone(), json(value)))
        .collect()
}

const BLOCK_EMBEDS: [&str; 4] = ["table", "blockSdt", "pageBreak", "columnBreak"];

pub fn story_paragraphs(segments: Vec<StorySegment>) -> Vec<StoryParagraph> {
    let empty = || StoryParagraph {
        key: String::new(),
        leading: Vec::new(),
        units: Vec::new(),
        mark: Attrs::new(),
    };
    let mut paragraphs = Vec::new();
    let mut current = empty();
    for segment in segments {
        let attrs = Rc::new(attrs_of(&segment.attributes));
        match segment.content {
            SegmentContent::Text(text) => {
                current.units.extend(text.chars().map(|ch| Unit {
                    item: Item::Char(ch),
                    attrs: attrs.clone(),
                }));
            }
            SegmentContent::OtherEmbed { kind, payload }
                if BLOCK_EMBEDS.contains(&kind.as_str()) && current.units.is_empty() =>
            {
                current.leading.push((kind, attrs_of(&payload)));
            }
            SegmentContent::OtherEmbed { kind, payload } => current.units.push(Unit {
                item: Item::Embed {
                    kind,
                    payload: attrs_of(&payload),
                },
                attrs,
            }),
            SegmentContent::Pilcrow(properties) => {
                current.key = properties.para_id;
                current.mark = attrs_of(&properties.values);
                paragraphs.push(std::mem::replace(&mut current, empty()));
            }
        }
    }
    paragraphs
}

impl StoryParagraph {
    fn attrs(&self, unit: usize) -> &Attrs {
        &self.units[unit].attrs
    }

    pub fn unit_at_story_offset(&self, offset: u32) -> usize {
        let mut units = self.leading.len() as u32;
        for (index, unit) in self.units.iter().enumerate() {
            if units >= offset {
                return index;
            }
            units += match &unit.item {
                Item::Char(ch) => ch.len_utf16() as u32,
                Item::Embed { .. } => 1,
            };
        }
        self.units.len()
    }

    pub fn text(&self) -> String {
        self.units
            .iter()
            .map(|unit| match &unit.item {
                Item::Char(ch) => *ch,
                Item::Embed { .. } => '\u{fffc}',
            })
            .collect()
    }
}

#[derive(Clone)]
struct SourceRun {
    run: Run,
    links: Vec<Hyperlink>,
}

#[derive(Clone)]
enum Leaf {
    Content {
        run: usize,
        content: Box<RunContent>,
    },
    Node(Box<InlineNode>),
}

struct SourceUnits {
    runs: Vec<SourceRun>,
    leaves: Vec<Leaf>,
    expected: Vec<Option<char>>,
    zero_width: Vec<(usize, ParagraphContent)>,
}

fn content_units(content: &RunContent) -> Vec<(Option<char>, RunContent)> {
    let one = |ch: char| vec![(Some(ch), content.clone())];
    match content {
        RunContent::Text {
            text,
            preserve_space,
        } => text
            .chars()
            .map(|ch| {
                (
                    Some(ch),
                    RunContent::Text {
                        text: ch.to_string(),
                        preserve_space: *preserve_space,
                    },
                )
            })
            .collect(),
        RunContent::Tab => one('\t'),
        RunContent::SoftHyphen => one('\u{ad}'),
        RunContent::NoBreakHyphen => one('\u{2011}'),
        RunContent::Symbol { char, .. } => u32::from_str_radix(char, 16)
            .ok()
            .and_then(char::from_u32)
            .map(|ch| vec![(Some(ch), content.clone())])
            .unwrap_or_default(),
        RunContent::Break { break_type, .. }
            if break_type
                .as_deref()
                .is_none_or(|kind| kind == "textWrapping") =>
        {
            vec![(None, content.clone())]
        }
        RunContent::CommentReference { .. }
        | RunContent::Drawing { .. }
        | RunContent::HorizontalRule { .. }
        | RunContent::Shape { .. }
        | RunContent::Chart { .. }
        | RunContent::OpaqueDrawing { .. }
        | RunContent::FootnoteRef { .. }
        | RunContent::EndnoteRef { .. } => vec![(None, content.clone())],
        _ => Vec::new(),
    }
}

impl SourceUnits {
    fn of(paragraph: &Paragraph) -> Self {
        let mut units = SourceUnits {
            runs: Vec::new(),
            leaves: Vec::new(),
            expected: Vec::new(),
            zero_width: Vec::new(),
        };
        for content in &paragraph.content {
            match content {
                ParagraphContent::Inline(node) => units.node(node, &[]),
                ParagraphContent::Tracked(tracked) => {
                    for node in &tracked.content {
                        units.node(node, &[]);
                    }
                }
                ParagraphContent::CommentRange(_) => {}
                other => units.zero_width.push((units.leaves.len(), other.clone())),
            }
        }
        units
    }

    fn node(&mut self, node: &InlineNode, links: &[Hyperlink]) {
        match node {
            InlineNode::Run(run) => {
                self.runs.push(SourceRun {
                    run: Run {
                        content: Vec::new(),
                        ..run.clone()
                    },
                    links: links.to_vec(),
                });
                let index = self.runs.len() - 1;
                for content in &run.content {
                    for (ch, content) in content_units(content) {
                        self.expected.push(ch);
                        self.leaves.push(Leaf::Content {
                            run: index,
                            content: Box::new(content),
                        });
                    }
                }
            }
            InlineNode::Hyperlink(link) => {
                let mut inner = links.to_vec();
                inner.push(Hyperlink {
                    children: Vec::new(),
                    structured_children: None,
                    ..(**link).clone()
                });
                for child in &link.children {
                    self.node(child, &inner);
                }
            }
            InlineNode::Tracked(tracked) => {
                for child in &tracked.content {
                    self.node(child, links);
                }
            }
            InlineNode::SimpleField(_)
            | InlineNode::ComplexField(_)
            | InlineNode::InlineSdt(_)
            | InlineNode::Math(_) => {
                self.expected.push(None);
                self.leaves.push(Leaf::Node(Box::new(node.clone())));
            }
            InlineNode::BookmarkStart(_) | InlineNode::BookmarkEnd(_) => {}
            InlineNode::RawXml(_) => self
                .zero_width
                .push((self.leaves.len(), ParagraphContent::Inline(node.clone()))),
        }
    }

    fn matches(&self, paragraph: &StoryParagraph) -> bool {
        self.expected.len() == paragraph.units.len()
            && self
                .expected
                .iter()
                .zip(&paragraph.units)
                .all(|(expected, unit)| match (expected, &unit.item) {
                    (Some(ch), Item::Char(actual)) => ch == actual,
                    (None, Item::Embed { .. }) => true,
                    _ => false,
                })
    }
}

fn bookmark_nodes(paragraph: &Paragraph) -> BTreeMap<(String, &'static str), InlineNode> {
    fn visit(nodes: &[InlineNode], found: &mut BTreeMap<(String, &'static str), InlineNode>) {
        for node in nodes {
            match node {
                InlineNode::BookmarkStart(start) => {
                    found.insert(
                        (
                            id_text(&serde_json::to_value(start).unwrap_or_default()["id"]),
                            "start",
                        ),
                        node.clone(),
                    );
                }
                InlineNode::BookmarkEnd(end) => {
                    found.insert(
                        (
                            id_text(&serde_json::to_value(end).unwrap_or_default()["id"]),
                            "end",
                        ),
                        node.clone(),
                    );
                }
                InlineNode::Hyperlink(link) => visit(&link.children, found),
                InlineNode::Tracked(tracked) => visit(&tracked.content, found),
                _ => {}
            }
        }
    }
    let mut found = BTreeMap::new();
    for content in &paragraph.content {
        match content {
            ParagraphContent::Inline(node) => visit(std::slice::from_ref(node), &mut found),
            ParagraphContent::Tracked(tracked) => visit(&tracked.content, &mut found),
            _ => {}
        }
    }
    found
}

fn id_text(value: &Value) -> String {
    match value {
        Value::Number(number) => number
            .as_f64()
            .map_or_else(|| number.to_string(), super::js_number),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub enum CommentMarkKind {
    Start,
    End,
    Reference,
}

#[derive(Clone)]
pub struct CommentMark {
    pub id: f64,
    pub at: u32,
    pub kind: CommentMarkKind,
}

pub struct Rebuild<'a> {
    pub source: Option<(&'a Paragraph, &'a StoryParagraph)>,
    pub edited: &'a StoryParagraph,
    pub comments: Vec<CommentMark>,
}

pub struct Ids<'a> {
    pub revisions: &'a mut BTreeMap<String, f64>,
    pub next_revision: &'a mut f64,
}

impl Ids<'_> {
    fn revision(&mut self, value: &Value) -> f64 {
        if let Some(id) = value.as_f64() {
            return id;
        }
        let key = id_text(value);
        if let Some(id) = self.revisions.get(&key) {
            return *id;
        }
        let id = *self.next_revision;
        *self.next_revision += 1.0;
        self.revisions.insert(key, id);
        id
    }
}

enum Origin {
    Source(usize),
    New,
}

enum Piece {
    Run {
        source: Option<usize>,
        restyled_unit: Option<usize>,
        attrs: Attrs,
        contents: Vec<RunContent>,
    },
    Node {
        node: InlineNode,
        attrs: Attrs,
    },
    Mark(ParagraphContent),
}

struct Alignment {
    kept: Vec<Option<usize>>,
    old_to_new_position: Vec<usize>,
}

fn align(was: &StoryParagraph, now: &StoryParagraph) -> Alignment {
    let (old, new) = (&was.units, &now.units);
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(a, b)| a.item == b.item)
        .count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a.item == b.item)
        .count();
    let mut kept = vec![None; new.len()];
    for (index, slot) in kept.iter_mut().enumerate().take(prefix) {
        *slot = Some(index);
    }
    for back in 0..suffix {
        kept[new.len() - 1 - back] = Some(old.len() - 1 - back);
    }
    let old_to_new_position = (0..=old.len())
        .map(|at| {
            if at <= prefix {
                at
            } else if at >= old.len() - suffix {
                new.len() - (old.len() - at)
            } else {
                new.len() - suffix
            }
        })
        .collect();
    Alignment {
        kept,
        old_to_new_position,
    }
}

fn comment_reference(id: f64) -> Result<InlineNode, String> {
    serde_json::from_value(json!({
        "type": "run",
        "formatting": {"styleId": "CommentReference"},
        "content": [{"type": "commentReference", "id": id}],
    }))
    .map_err(|error| format!("comment reference: {error}"))
}

fn new_content(item: &Item, attrs: &Attrs) -> Result<Piece, String> {
    let run = |content: RunContent| Piece::Run {
        source: None,
        restyled_unit: None,
        attrs: attrs.clone(),
        contents: vec![content],
    };
    Ok(match item {
        Item::Char('\t') => run(RunContent::Tab),
        Item::Char('\u{ad}') => run(RunContent::SoftHyphen),
        Item::Char('\u{2011}') => run(RunContent::NoBreakHyphen),
        Item::Char(ch) => run(RunContent::Text {
            text: ch.to_string(),
            preserve_space: Some(true),
        }),
        Item::Embed { kind, payload } => match kind.as_str() {
            "break" => run(RunContent::Break {
                break_type: None,
                clear: None,
            }),
            "noteRef" => match (payload.get("footnoteRefId"), payload.get("endnoteRefId")) {
                (Some(id), _) => run(RunContent::FootnoteRef {
                    id: id.as_f64().ok_or("a footnote reference without an id")?,
                    custom_mark_follows: None,
                }),
                (_, Some(id)) => run(RunContent::EndnoteRef {
                    id: id.as_f64().ok_or("an endnote reference without an id")?,
                    custom_mark_follows: None,
                }),
                _ => return Err("a note reference names no note".to_owned()),
            },
            "field" if payload.get("modelKind") == Some(&json!("commentReference")) => {
                run(RunContent::CommentReference {
                    id: payload.get("commentId").and_then(Value::as_f64),
                })
            }
            "field" => {
                let data = payload
                    .get("fieldData")
                    .and_then(Value::as_str)
                    .ok_or("a new field has no field data")?;
                let node: InlineNode =
                    serde_json::from_str(data).map_err(|error| format!("field data: {error}"))?;
                Piece::Node {
                    node,
                    attrs: attrs.clone(),
                }
            }
            "image" => run(new_image(payload)?),
            other => return Err(format!("an inserted {other} has no Word form here")),
        },
    })
}

const EMU_PER_PIXEL: f64 = 9525.0;

fn new_image(payload: &Attrs) -> Result<RunContent, String> {
    let src = payload
        .get("src")
        .and_then(Value::as_str)
        .ok_or("an inserted image has no source")?;
    let emu = |key: &str| {
        payload
            .get(key)
            .and_then(Value::as_f64)
            .map(|pixels| (pixels * EMU_PER_PIXEL).round())
            .ok_or(format!("an inserted image has no {key}"))
    };
    let mut image = json!({
        "type": "image",
        "rId": "",
        "src": src,
        "size": {"width": emu("width")?, "height": emu("height")?},
        "wrap": {"type": "inline"},
    });
    for key in ["alt", "title"] {
        if let Some(value) = payload.get(key).filter(|value| !value.is_null()) {
            image[key] = value.clone();
        }
    }
    Ok(RunContent::Drawing {
        image: serde_json::from_value(image).map_err(|error| format!("image: {error}"))?,
        drawing_properties: None,
    })
}

fn tracked_key(attrs: &Attrs) -> Option<(&'static str, Value)> {
    ["ins", "del"]
        .into_iter()
        .find_map(|key| formatting::present(attrs.get(key)).map(|value| (key, value.clone())))
}

fn link_key(attrs: &Attrs) -> Option<Value> {
    formatting::present(attrs.get("hyperlink")).cloned()
}

pub fn rebuild(
    rebuild: &Rebuild,
    template: Option<&Paragraph>,
    ids: &mut Ids,
) -> Result<Paragraph, String> {
    let edited = rebuild.edited;
    let source = match rebuild.source {
        Some((paragraph, baseline)) => {
            let units = SourceUnits::of(paragraph);
            if !units.matches(baseline) {
                return Err(format!(
                    "the source paragraph {} does not read as the editor holds it",
                    edited.key
                ));
            }
            Some((paragraph, baseline, units))
        }
        None => None,
    };
    let alignment = match &source {
        Some((_, baseline, _)) => align(baseline, edited),
        None => Alignment {
            kept: vec![None; edited.units.len()],
            old_to_new_position: vec![0],
        },
    };
    let origins: Vec<Origin> = alignment
        .kept
        .iter()
        .enumerate()
        .map(|(index, kept)| match (kept, &source) {
            (Some(at), Some((_, baseline, _))) if baseline.attrs(*at) == edited.attrs(index) => {
                Origin::Source(*at)
            }
            _ => Origin::New,
        })
        .collect();

    let mut marks: BTreeMap<usize, Vec<ParagraphContent>> = BTreeMap::new();
    if let Some((paragraph, _, units)) = &source {
        for (at, content) in &units.zero_width {
            marks
                .entry(alignment.old_to_new_position[*at])
                .or_default()
                .push(content.clone());
        }
        let bookmarks = bookmark_nodes(paragraph);
        if let Some(Value::Array(live)) = edited.mark.get("bookmarks") {
            for bookmark in live {
                let kind = if bookmark["kind"] == "start" {
                    "start"
                } else {
                    "end"
                };
                if let (Some(node), Some(offset)) = (
                    bookmarks.get(&(id_text(&bookmark["id"]), kind)),
                    bookmark["offset"].as_u64(),
                ) {
                    marks
                        .entry(edited.unit_at_story_offset(offset as u32))
                        .or_default()
                        .push(ParagraphContent::Inline(node.clone()));
                }
            }
        }
    }
    let mut references = Vec::new();
    for comment in &rebuild.comments {
        let at = edited.unit_at_story_offset(comment.at);
        let node_type = match comment.kind {
            CommentMarkKind::Reference => {
                references.push((at, comment.id));
                continue;
            }
            CommentMarkKind::Start => "commentRangeStart",
            CommentMarkKind::End => "commentRangeEnd",
        };
        marks
            .entry(at)
            .or_default()
            .push(ParagraphContent::CommentRange(CommentRange {
                node_type: node_type.to_owned(),
                id: comment.id,
                offset: None,
            }));
    }

    let mut boundary = |index: usize, pieces: &mut Vec<Piece>| -> Result<(), String> {
        if let Some(found) = marks.remove(&index) {
            pieces.extend(found.into_iter().map(Piece::Mark));
        }
        for (_, id) in references.iter().filter(|(at, _)| *at == index) {
            pieces.push(Piece::Node {
                node: comment_reference(*id)?,
                attrs: Attrs::new(),
            });
        }
        Ok(())
    };
    let mut pieces: Vec<Piece> = Vec::new();
    for (index, origin) in origins.iter().enumerate() {
        boundary(index, &mut pieces)?;
        let item = &edited.units[index].item;
        let attrs = edited.attrs(index);
        match (origin, &source) {
            (Origin::Source(at), Some((_, _, units))) => match &units.leaves[*at] {
                Leaf::Content { run, content } => match pieces.last_mut() {
                    Some(Piece::Run {
                        source: Some(last),
                        attrs: last_attrs,
                        contents,
                        ..
                    }) if last == run && last_attrs == attrs => contents.push((**content).clone()),
                    _ => pieces.push(Piece::Run {
                        source: Some(*run),
                        restyled_unit: None,
                        attrs: attrs.clone(),
                        contents: vec![(**content).clone()],
                    }),
                },
                Leaf::Node(node) => pieces.push(Piece::Node {
                    node: (**node).clone(),
                    attrs: attrs.clone(),
                }),
            },
            _ => match new_content(item, attrs)? {
                Piece::Run { contents, .. } => match pieces.last_mut() {
                    Some(Piece::Run {
                        attrs: last_attrs,
                        contents: last,
                        ..
                    }) if last_attrs == attrs => last.extend(contents),
                    _ => pieces.push(Piece::Run {
                        source: None,
                        restyled_unit: alignment.kept[index],
                        attrs: attrs.clone(),
                        contents,
                    }),
                },
                other => pieces.push(other),
            },
        }
    }
    boundary(edited.units.len(), &mut pieces)?;
    absorb_new_runs(&mut pieces);

    let units = source.as_ref().map(|(_, _, units)| units);
    let baseline = source.as_ref().map(|(_, baseline, _)| *baseline);
    let default_run = edited
        .mark
        .get("defaultTextFormatting")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut entries = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        entries.push(match piece {
            Piece::Run {
                source: Some(run),
                contents,
                attrs,
                ..
            } => {
                let run = &units.ok_or("a source run outside its paragraph")?.runs[*run];
                Entry::Node(
                    attrs.clone(),
                    InlineNode::Run(Run {
                        content: merge_text(contents.clone()),
                        ..run.run.clone()
                    }),
                )
            }
            Piece::Run {
                source: None,
                restyled_unit,
                contents,
                attrs,
            } => {
                if formatting::present(attrs.get("rPrChange")).is_some() {
                    return Err("a tracked formatting change has no Word form here yet".to_owned());
                }
                let (direct, was) =
                    source_formatting(&pieces, index, *restyled_unit, units, baseline)
                        .unwrap_or_else(|| (Map::new(), default_run.clone()));
                let formatting =
                    formatting::rebase_run(&direct, &was, &formatting::resolved_run(attrs));
                Entry::Node(
                    attrs.clone(),
                    InlineNode::Run(Run {
                        node_type: RunType::Run,
                        formatting: formatting::text_formatting(formatting)?,
                        property_changes: None,
                        content: merge_text(contents.clone()),
                        direction_scopes: Vec::new(),
                    }),
                )
            }
            Piece::Node { node, attrs } => Entry::Node(attrs.clone(), node.clone()),
            Piece::Mark(content) => Entry::Mark(content.clone()),
        });
    }

    let mut content = group(&entries, units, ids);
    let breaks_before = |paragraph: &StoryParagraph| -> Vec<String> {
        paragraph
            .leading
            .iter()
            .filter(|(kind, _)| kind == "pageBreak" || kind == "columnBreak")
            .map(|(kind, _)| kind.trim_end_matches("Break").to_owned())
            .collect()
    };
    let breaks = breaks_before(edited);
    if baseline.is_none_or(|baseline| breaks_before(baseline) != breaks) {
        let runs: Vec<ParagraphContent> = breaks
            .into_iter()
            .map(|kind| {
                Ok(ParagraphContent::Inline(InlineNode::Run(Run {
                    node_type: RunType::Run,
                    formatting: formatting::text_formatting(Map::new())?,
                    property_changes: None,
                    content: vec![RunContent::Break {
                        break_type: Some(kind),
                        clear: None,
                    }],
                    direction_scopes: Vec::new(),
                })))
            })
            .collect::<Result<_, String>>()?;
        content.splice(0..0, runs);
    }
    let base = template.or(source.as_ref().map(|(paragraph, _, _)| *paragraph));
    let was = baseline.map(|baseline| &baseline.mark);
    let formatting = match (base, was) {
        (Some(base), Some(was)) => {
            formatting::rebase_paragraph(base.formatting.as_ref(), was, &edited.mark)?
        }
        (Some(base), None) => base.formatting.clone(),
        (None, _) => formatting::rebase_paragraph(None, &Attrs::new(), &edited.mark)?,
    };
    let source_paragraph = source.as_ref().map(|(paragraph, _, _)| *paragraph);
    let section_properties = match (source_paragraph, was) {
        (Some(paragraph), Some(was)) if was.get("sectPr") == edited.mark.get("sectPr") => {
            paragraph.section_properties.clone()
        }
        _ => super::sections::properties(edited.mark.get("sectPr"))?,
    };
    let paragraph = match source_paragraph {
        Some(paragraph) => Paragraph {
            content,
            formatting,
            section_properties,
            ..paragraph.clone()
        },
        None => Paragraph {
            node_type: "paragraph".to_owned(),
            para_id: None,
            repeated_para_id: None,
            para_id_attribute: None,
            source_ordinal: None,
            text_id: None,
            extra_attributes: Vec::new(),
            formatting,
            property_changes: None,
            p_pr_ins: None,
            p_pr_del: None,
            content,
            list_rendering: None,
            rendered_page_break_before: None,
            section_properties,
        },
    };
    Ok(paragraph)
}

fn merge_text(contents: Vec<RunContent>) -> Vec<RunContent> {
    let mut merged: Vec<RunContent> = Vec::new();
    for content in contents {
        if let (Some(RunContent::Text { text, .. }), RunContent::Text { text: more, .. }) =
            (merged.last_mut(), &content)
        {
            text.push_str(more);
            continue;
        }
        merged.push(content);
    }
    for content in &mut merged {
        if let RunContent::Text {
            text,
            preserve_space,
        } = content
            && (text.starts_with(' ') || text.ends_with(' ') || text.contains("  "))
        {
            *preserve_space = Some(true);
        }
    }
    merged
}

fn absorb_new_runs(pieces: &mut Vec<Piece>) {
    let mut index = 0;
    while index + 1 < pieces.len() {
        let joins = matches!(
            (&pieces[index], &pieces[index + 1]),
            (Piece::Run { source: None, attrs: a, .. }, Piece::Run { source: Some(_), attrs: b, .. }) if a == b
        );
        if joins {
            let Piece::Run { contents, .. } = pieces.remove(index) else {
                unreachable!("matched above")
            };
            if let Piece::Run { contents: next, .. } = &mut pieces[index] {
                let mut joined = contents;
                joined.append(next);
                *next = joined;
            }
            continue;
        }
        let joins_back = matches!(
            (&pieces[index], &pieces[index + 1]),
            (Piece::Run { source: Some(_), attrs: a, .. }, Piece::Run { source: None, attrs: b, .. }) if a == b
        );
        if joins_back {
            let Piece::Run { contents, .. } = pieces.remove(index + 1) else {
                unreachable!("matched above")
            };
            if let Piece::Run { contents: last, .. } = &mut pieces[index] {
                last.extend(contents);
            }
            continue;
        }
        index += 1;
    }
}

fn source_formatting(
    pieces: &[Piece],
    index: usize,
    restyled_unit: Option<usize>,
    units: Option<&SourceUnits>,
    baseline: Option<&StoryParagraph>,
) -> Option<(Map<String, Value>, Map<String, Value>)> {
    let (units, baseline) = (units?, baseline?);
    if let Some(at) = restyled_unit
        && let Leaf::Content { run, .. } = &units.leaves[at]
    {
        let direct = formatting::to_map(units.runs[*run].run.formatting.as_ref());
        return Some((direct, formatting::resolved_run(baseline.attrs(at))));
    }
    let near = pieces[..index]
        .iter()
        .rev()
        .chain(&pieces[index + 1..])
        .find_map(|piece| match piece {
            Piece::Run {
                source: Some(run), ..
            } => Some(*run),
            _ => None,
        })?;
    let first = units
        .leaves
        .iter()
        .position(|leaf| matches!(leaf, Leaf::Content { run, .. } if *run == near))?;
    let direct = formatting::to_map(units.runs[near].run.formatting.as_ref());
    Some((direct, formatting::resolved_run(baseline.attrs(first))))
}

enum Entry {
    Node(Attrs, InlineNode),
    Mark(ParagraphContent),
}

type GroupKey = (Option<(&'static str, Value)>, Option<Value>);

fn group(entries: &[Entry], units: Option<&SourceUnits>, ids: &mut Ids) -> Vec<ParagraphContent> {
    let mut content = Vec::new();
    let mut index = 0;
    while index < entries.len() {
        let attrs = match &entries[index] {
            Entry::Mark(mark) => {
                content.push(mark.clone());
                index += 1;
                continue;
            }
            Entry::Node(attrs, _) => attrs,
        };
        let tracked = tracked_key(attrs);
        let end = (index..entries.len())
            .find(|at| match &entries[*at] {
                Entry::Mark(_) => true,
                Entry::Node(attrs, _) => tracked_key(attrs) != tracked,
            })
            .unwrap_or(entries.len());
        let nodes: Vec<(GroupKey, InlineNode)> = entries[index..end]
            .iter()
            .filter_map(|entry| match entry {
                Entry::Node(attrs, node) => {
                    Some(((tracked_key(attrs), link_key(attrs)), node.clone()))
                }
                Entry::Mark(_) => None,
            })
            .collect();
        let inner = links(&nodes, units);
        match tracked {
            None => content.extend(inner.into_iter().map(ParagraphContent::Inline)),
            Some((kind, value)) => content.push(ParagraphContent::Tracked(TrackedInline {
                node_type: if kind == "ins" {
                    "insertion"
                } else {
                    "deletion"
                }
                .to_owned(),
                info: TrackedChangeInfo {
                    id: ids.revision(&value["id"]),
                    author: value["author"].as_str().unwrap_or_default().to_owned(),
                    date: value["date"].as_str().map(str::to_owned),
                },
                content: inner,
            })),
        }
        index = end;
    }
    content
}

fn links(nodes: &[(GroupKey, InlineNode)], units: Option<&SourceUnits>) -> Vec<InlineNode> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < nodes.len() {
        let Some(link) = nodes[index].0.1.clone() else {
            out.push(nodes[index].1.clone());
            index += 1;
            continue;
        };
        let end = (index..nodes.len())
            .find(|at| nodes[*at].0.1.as_ref() != Some(&link))
            .unwrap_or(nodes.len());
        let template = units.and_then(|units| {
            units.runs.iter().find_map(|run| {
                run.links
                    .iter()
                    .find(|source| same_link(source, &link))
                    .cloned()
            })
        });
        let text = |key: &str| link[key].as_str().map(str::to_owned);
        let fresh = template.is_none();
        let hyperlink = template.unwrap_or_else(|| Hyperlink {
            node_type: HyperlinkType::Hyperlink,
            relationship_id: None,
            href: text("href"),
            anchor: text("anchor"),
            tooltip: text("tooltip"),
            target: None,
            history: link["history"].as_bool(),
            doc_location: None,
            children: Vec::new(),
            structured_children: None,
        });
        out.push(InlineNode::Hyperlink(Box::new(Hyperlink {
            children: nodes[index..end]
                .iter()
                .map(|(_, node)| match node.clone() {
                    InlineNode::Run(run) if fresh => InlineNode::Run(styled_as_link(run)),
                    node => node,
                })
                .collect(),
            ..hyperlink
        })));
        index = end;
    }
    out
}

fn styled_as_link(mut run: Run) -> Run {
    run.formatting
        .get_or_insert_with(Default::default)
        .style_id
        .get_or_insert_with(|| super::styles::HYPERLINK.to_owned());
    run
}

fn same_link(source: &Hyperlink, link: &Value) -> bool {
    source.href.as_deref() == link["href"].as_str()
        && source.anchor.as_deref() == link["anchor"].as_str()
        && source.relationship_id.as_deref() == link["rId"].as_str()
}
