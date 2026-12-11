use std::collections::BTreeMap;
use std::sync::Arc;

use docx_edit::{
    ColorPatch, InlineFormatDelta, ListKind, Loc, ParaAttrDelta, ParaSelector, Patch, SegmentContent, SimpleFormat,
    StoryRange, StrikePatch, StyleResolver, UnderlinePatch,
};
use docx_parse::StyleDefinitions;
use yrs::Any;

use super::{Change, Class, Engine, Layout, Paragraph, clusters, edit_ctx};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font: Option<String>,
    pub size: Option<f64>,
    pub color: Option<String>,
    pub highlight: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Bullet,
    Numbered,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub style: Option<String>,
    pub align: Option<String>,
    pub list: Option<List>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formatting {
    pub marks: Marks,
    pub look: Look,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub id: String,
    pub name: String,
}

pub type StyleList = Arc<Vec<Style>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Bold,
    Italic,
    Underline,
    Strike,
    Font(String),
    Size(f64),
    Color(Option<String>),
    Highlight(Option<String>),
    Align(&'static str),
    Style(String),
    List(List),
    Indent(bool),
}

impl Command {
    fn simple(&self) -> Option<SimpleFormat> {
        Some(match self {
            Command::Bold => SimpleFormat::Bold,
            Command::Italic => SimpleFormat::Italic,
            Command::Underline => SimpleFormat::Underline,
            Command::Strike => SimpleFormat::Strike,
            _ => return None,
        })
    }

    fn patch(&self) -> InlineFormatDelta {
        match self {
            Command::Size(size) => InlineFormatDelta { font_size: Patch::Set(*size), ..Default::default() },
            Command::Color(color) => InlineFormatDelta { color: color.as_ref().map_or(Patch::Clear, |color| Patch::Set(rgb(color))), ..Default::default() },
            Command::Highlight(highlight) => InlineFormatDelta { highlight: highlight.clone().map_or(Patch::Clear, Patch::Set), ..Default::default() },
            _ => InlineFormatDelta::default(),
        }
    }

    fn applied(&self, marks: &Marks) -> Option<Marks> {
        let mut marks = marks.clone();
        match self {
            Command::Bold => marks.bold = !marks.bold,
            Command::Italic => marks.italic = !marks.italic,
            Command::Underline => marks.underline = !marks.underline,
            Command::Strike => marks.strike = !marks.strike,
            Command::Font(font) => marks.font = Some(font.clone()),
            Command::Size(size) => marks.size = Some(*size),
            Command::Color(color) => marks.color = color.clone(),
            Command::Highlight(highlight) => marks.highlight = highlight.clone(),
            _ => return None,
        }
        Some(marks)
    }
}

impl From<List> for ListKind {
    fn from(list: List) -> Self {
        match list {
            List::Bullet => ListKind::Bullet,
            List::Numbered => ListKind::Numbered,
        }
    }
}

fn rgb(color: &String) -> ColorPatch {
    ColorPatch::Rgb(color.trim_start_matches('#').to_uppercase())
}

fn changed<T: PartialEq, U>(was: &Option<T>, now: &Option<T>, make: impl Fn(&T) -> U) -> Patch<U> {
    match now {
        _ if was == now => Patch::Keep,
        Some(value) => Patch::Set(make(value)),
        None => Patch::Clear,
    }
}

fn switched<U>(was: bool, now: bool, on: impl Fn() -> U) -> Patch<U> {
    match (was, now) {
        (false, true) => Patch::Set(on()),
        (true, false) => Patch::Clear,
        _ => Patch::Keep,
    }
}

fn delta(was: &Marks, now: &Marks) -> InlineFormatDelta {
    InlineFormatDelta {
        bold: switched(was.bold, now.bold, || true),
        italic: switched(was.italic, now.italic, || true),
        underline: switched(was.underline, now.underline, || UnderlinePatch { style: None, color: None }),
        strike: switched(was.strike, now.strike, || StrikePatch { double: false }),
        color: changed(&was.color, &now.color, rgb),
        highlight: changed(&was.highlight, &now.highlight, Clone::clone),
        font_size: changed(&was.size, &now.size, |size| *size),
        ..Default::default()
    }
}

fn font_family(was: Option<&Any>, font: &str) -> Any {
    let mut family = match was {
        Some(Any::Map(family)) => (**family).clone(),
        _ => Default::default(),
    };
    family.retain(|slot, _| slot != "asciiTheme" && slot != "hAnsiTheme");
    family.insert("ascii".into(), font.into());
    family.insert("hAnsi".into(), font.into());
    Any::Map(Arc::new(family))
}

fn text(value: Option<&Any>) -> Option<String> {
    match value {
        Some(Any::String(text)) => Some(text.to_string()),
        _ => None,
    }
}

fn number(value: Option<&Any>) -> Option<f64> {
    match value {
        Some(Any::Number(number)) => Some(*number),
        Some(Any::BigInt(number)) => Some(*number as f64),
        _ => None,
    }
}

fn field<'a>(attrs: &'a BTreeMap<String, Any>, key: &str, name: &str) -> Option<&'a Any> {
    match attrs.get(key) {
        Some(Any::Map(map)) => map.get(name),
        _ => None,
    }
}

pub(super) fn marks(attrs: &BTreeMap<String, Any>) -> Marks {
    let on = |key: &str| attrs.get(key) == Some(&Any::Bool(true));
    let highlight = match attrs.get("highlight") {
        Some(Any::Map(map)) => text(map.get("color")),
        other => text(other),
    };
    Marks {
        bold: on("bold"),
        italic: on("italic"),
        underline: matches!(attrs.get("underline"), Some(Any::Map(_))) && text(field(attrs, "underline", "style")).as_deref() != Some("none"),
        strike: matches!(attrs.get("strike"), Some(Any::Map(_))) || on("strike"),
        font: text(field(attrs, "fontFamily", "ascii")),
        size: number(field(attrs, "fontSize", "size")).map(|half_points| half_points / 2.),
        color: text(field(attrs, "textColor", "rgb")).filter(|rgb| rgb.len() == 6).map(|rgb| format!("#{}", rgb.to_lowercase())),
        highlight: highlight.filter(|color| color != "none"),
    }
}

pub(super) fn look(values: &BTreeMap<String, Any>) -> Look {
    let listed = number(field(values, "numPr", "numId")).is_some_and(|id| id != 0.);
    let list = listed.then(|| if values.get("listIsBullet") == Some(&Any::Bool(true)) { List::Bullet } else { List::Numbered });
    Look { style: text(values.get("pStyle")), align: text(values.get("alignment")), list }
}

pub(super) fn quick_styles(definitions: Option<&StyleDefinitions>) -> StyleList {
    let mut quick: Vec<_> = definitions
        .into_iter()
        .flat_map(|definitions| &definitions.styles)
        .filter(|style| style.style_type == "paragraph" && style.q_format == Some(true) && style.hidden != Some(true) && style.semi_hidden != Some(true))
        .collect();
    quick.sort_by(|a, b| a.ui_priority.unwrap_or(99.).total_cmp(&b.ui_priority.unwrap_or(99.)));
    Arc::new(
        quick
            .into_iter()
            .map(|style| {
                let name = style.name.clone().unwrap_or_else(|| style.style_id.clone());
                let mut chars = name.chars();
                let name = chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect());
                Style { id: style.style_id.clone(), name }
            })
            .collect(),
    )
}

fn style_parts(source: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(source)).map_err(|e| e.to_string())?;
    ["word/settings.xml", "word/theme/theme1.xml", "word/styles.xml"]
        .into_iter()
        .filter_map(|name| {
            let mut file = archive.by_name(name).ok()?;
            let mut data = Vec::new();
            Some(std::io::Read::read_to_end(&mut file, &mut data).map(|_| (name.to_owned(), data)).map_err(|e| e.to_string()))
        })
        .collect()
}

impl Paragraph {
    fn marks_at(&self, unit: u32) -> Marks {
        self.marks.iter().rev().find(|(start, _)| *start <= unit).map(|(_, marks)| marks.clone()).unwrap_or_default()
    }

    pub(super) fn shift_marks(&mut self, at: u32, removed: u32, inserted: u32) {
        for (start, _) in &mut self.marks {
            *start = if *start >= at + removed && *start > 0 {
                *start - removed + inserted
            } else if *start > at {
                at
            } else {
                *start
            };
        }
    }
}

impl Layout {
    pub fn formatting(&self, anchor: &Loc, head: &Loc) -> Formatting {
        let from = if self.order(anchor, head).is_le() { anchor } else { head };
        let Some(paragraph) = self.outline.find(from).map(|index| &self.outline.0[index]) else { return Formatting::default() };
        let unit = if anchor == head { from.offset.saturating_sub(1) } else { from.offset };
        Formatting { marks: paragraph.marks_at(unit), look: paragraph.look.clone() }
    }

    fn word_around(&self, at: &Loc) -> Option<(Loc, Loc)> {
        let paragraph = &self.outline.0[self.outline.find(at)?];
        let clusters = clusters(&paragraph.text);
        let offset = at.offset as usize;
        let after = clusters.partition_point(|(start, _)| *start < offset);
        let word = |index: usize| clusters.get(index).is_some_and(|(_, class)| *class == Class::Word);
        if after == 0 || clusters.get(after).is_none_or(|(start, _)| *start != offset) || !word(after) || !word(after - 1) {
            return None;
        }
        let mut start = after - 1;
        while start > 0 && word(start - 1) {
            start -= 1;
        }
        let mut end = after;
        while word(end) {
            end += 1;
        }
        let end = clusters.get(end).map_or(paragraph.text.len(), |(start, _)| *start);
        Some((paragraph.loc(clusters[start].0 as u64), paragraph.loc(end as u64)))
    }

    fn paragraphs_between(&self, from: &Loc, to: &Loc) -> Vec<String> {
        let (Some(first), Some(last)) = (self.outline.find(from), self.outline.find(to)) else { return Vec::new() };
        self.outline.0[first..=last.max(first)].iter().filter(|paragraph| paragraph.story == from.story).map(|paragraph| paragraph.para.clone()).collect()
    }
}

impl Engine {
    pub fn styles(&self) -> StyleList {
        self.styles.clone()
    }

    pub fn pending(&self) -> Option<&Marks> {
        self.pending.as_ref()
    }

    pub fn format(&mut self, command: Command) -> Result<(), String> {
        let (anchor, head) = self.selection.clone().ok_or("there is no caret")?;
        self.flush()?;
        let (from, to) = if self.layout.order(&anchor, &head).is_le() { (anchor, head) } else { (head, anchor) };
        let ctx = edit_ctx();
        let doc = self.engine.doc();
        let mut one_paragraph = None;
        if command.applied(&Marks::default()).is_some() {
            let around = if from == to { self.layout.word_around(&from) } else { Some((from.clone(), to)) };
            let Some((from, to)) = around else {
                let typing = self.pending.clone().unwrap_or_else(|| self.layout.formatting(&from, &from).marks);
                self.pending = command.applied(&typing);
                return Ok(());
            };
            let range = StoryRange::new(from.story.clone(), self.locate(&from)?.index, self.locate(&to)?.index);
            self.history.add_undo_barrier();
            match (command.simple(), &command) {
                (Some(simple), _) => doc.toggle_format(&ctx, range, simple).map(drop).map_err(|e| e.to_string())?,
                (None, Command::Font(font)) => self.set_font(&range, font)?,
                (None, _) => doc.format_range(&ctx, range, &command.patch()).map(drop).map_err(|e| e.to_string())?,
            }
            one_paragraph = (from.story == to.story && from.para == to.para).then_some(from);
        } else {
            let ids = self.layout.paragraphs_between(&from, &to);
            let first = ids.first().ok_or("no paragraph is selected")?.clone();
            let look = self.layout.formatting(&from, &from).look;
            let all = ParaSelector::Many(ids.clone());
            let set = |delta: ParaAttrDelta| doc.set_paragraph_attrs(&ctx, &all, &delta).map(drop).map_err(|e| e.to_string());
            self.history.add_undo_barrier();
            match command {
                Command::Align(align) => {
                    let align = if look.align.as_deref() == Some(align) { "left" } else { align };
                    set(ParaAttrDelta { alignment: Patch::Set(align.to_owned()), ..Default::default() })?;
                }
                Command::Style(id) => {
                    let styles = StyleResolver::from_parts(&style_parts(&self.source)?)?;
                    doc.restyle_paragraphs(&ctx, &all, &id, &styles).map_err(|e| e.to_string())?;
                }
                Command::List(list) if look.list == Some(list) => {
                    set(ParaAttrDelta { other: [("numPr".to_owned(), None)].into(), ..Default::default() })?;
                }
                Command::List(list) => {
                    for id in &ids {
                        let lead = Some(first.as_str()).filter(|lead| lead != id);
                        let attrs = doc.ensure_list_definition_after(&ctx, &from.story, id, list.into(), lead).map_err(|e| e.to_string())?;
                        let delta = ParaAttrDelta { other: attrs.into_iter().map(|(key, value)| (key, Some(value))).collect(), ..Default::default() };
                        doc.set_paragraph_attrs(&ctx, &ParaSelector::One(id.clone()), &delta).map_err(|e| e.to_string())?;
                    }
                }
                Command::Indent(deeper) if look.list.is_some() => {
                    for paragraph in doc.paragraphs(&from.story).map_err(|e| e.to_string())? {
                        let Some(Any::Map(numbering)) = paragraph.properties.get("numPr").filter(|_| ids.contains(&paragraph.para_id)) else { continue };
                        let level = number(numbering.get("ilvl")).unwrap_or(0.);
                        let level = if deeper { (level + 1.).min(8.) } else { (level - 1.).max(0.) };
                        let mut numbering = (**numbering).clone();
                        numbering.insert("ilvl".into(), Any::Number(level));
                        let delta = ParaAttrDelta { other: [("numPr".to_owned(), Some(Any::Map(Arc::new(numbering))))].into(), ..Default::default() };
                        doc.set_paragraph_attrs(&ctx, &ParaSelector::One(paragraph.para_id), &delta).map_err(|e| e.to_string())?;
                    }
                }
                Command::Indent(true) => doc.increase_indent(&ctx, &all, None).map(drop).map_err(|e| e.to_string())?,
                Command::Indent(false) => doc.decrease_indent(&ctx, &all, None).map(drop).map_err(|e| e.to_string())?,
                _ => return Ok(()),
            }
        }
        self.change = Some(Change::Edited);
        self.restyle(one_paragraph.as_ref())
    }

    pub(super) fn mark_typed(&mut self, from: &Loc, to: &Loc) -> Result<(), String> {
        let Some(wanted) = &self.pending else { return Ok(()) };
        let typed = self.layout.formatting(to, to).marks;
        let delta = delta(&typed, wanted);
        let font = wanted.font.clone().filter(|font| typed.font.as_ref() != Some(font));
        if delta.is_empty() && font.is_none() {
            return Ok(());
        }
        self.commit()?;
        let range = StoryRange::new(from.story.clone(), self.locate(from)?.index, self.locate(to)?.index);
        self.engine.doc().format_range(&edit_ctx(), range.clone(), &delta).map_err(|e| e.to_string())?;
        if let Some(font) = font {
            self.set_font(&range, &font)?;
        }
        self.restyle(Some(from))
    }

    fn set_font(&self, range: &StoryRange, font: &str) -> Result<(), String> {
        let doc = self.engine.doc();
        let mut start = 0;
        let mut runs = Vec::new();
        for segment in doc.story_segments(&range.story).map_err(|e| e.to_string())? {
            let length = match &segment.content {
                SegmentContent::Text(text) => text.encode_utf16().count() as u32,
                _ => 1,
            };
            let (from, to) = (start.max(range.start), (start + length).min(range.end));
            if from < to && matches!(segment.content, SegmentContent::Text(_)) {
                runs.push((from, to, font_family(segment.attributes.get("fontFamily"), font)));
            }
            start += length;
        }
        for (from, to, family) in runs {
            let delta = InlineFormatDelta { other: [("fontFamily".to_owned(), Some(family))].into(), ..Default::default() };
            doc.format_range(&edit_ctx(), StoryRange::new(range.story.clone(), from, to), &delta).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use docx_edit::Loc;
    use yrs::Any;

    use super::super::Engine;
    use super::{Command, List, Marks};
    use crate::docx::save::fixture::{self, Body, HEADING, LIST_TWO, PLAIN, PLAIN_TEXT, RUNS, SPACED};

    fn at(para: &str, offset: u32) -> Loc {
        Loc { story: "body".to_owned(), para: para.to_owned(), offset }
    }

    fn open() -> Engine {
        Engine::open(&fixture::docx(Body::Spliced)).unwrap()
    }

    fn reopened(engine: &mut Engine) -> Engine {
        let (doc, source) = engine.flushed().unwrap();
        Engine::open(&crate::docx::save::save(doc, source).unwrap().bytes).unwrap()
    }

    fn marks(engine: &Engine, from: u32, to: u32) -> Marks {
        engine.layout().formatting(&at(PLAIN, from), &at(PLAIN, to)).marks
    }

    fn property(engine: &Engine, para: &str, key: &str) -> Option<Any> {
        let paragraphs = engine.engine.doc().paragraphs("body").unwrap();
        paragraphs.into_iter().find(|paragraph| paragraph.para_id == para)?.properties.get(key).cloned()
    }

    #[test]
    fn character_formatting_on_a_selection_shows_at_the_caret_and_survives_saving() {
        let mut engine = open();
        engine.select(at(PLAIN, 2), at(PLAIN, 7));
        for command in [
            Command::Bold,
            Command::Italic,
            Command::Underline,
            Command::Strike,
            Command::Font("Georgia".to_owned()),
            Command::Size(18.),
            Command::Color(Some("#ff0000".to_owned())),
            Command::Highlight(Some("yellow".to_owned())),
        ] {
            engine.format(command).unwrap();
        }
        let wanted = Marks {
            bold: true,
            italic: true,
            underline: true,
            strike: true,
            font: Some("Georgia".to_owned()),
            size: Some(18.),
            color: Some("#ff0000".to_owned()),
            highlight: Some("yellow".to_owned()),
        };

        assert_eq!(marks(&engine, 2, 7), wanted);
        assert!(!marks(&engine, 8, 8).bold, "the space after the word stays plain");
        assert_eq!(marks(&reopened(&mut engine), 2, 7), wanted);
    }

    #[test]
    fn formatted_text_is_drawn_as_the_saved_document_draws_it() {
        let body = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/></w:rPr><w:t>Some plain words here</w:t></w:r></w:p>"#;
        let mut engine = Engine::open(&crate::docx::sample::docx(body)).unwrap();
        let para = engine.layout().outline.0[0].para.clone();
        engine.select(at(&para, 5), at(&para, 10));
        engine.format(Command::Bold).unwrap();
        engine.format(Command::Size(18.)).unwrap();
        engine.format(Command::Align("center")).unwrap();
        engine.select(at(&para, 11), at(&para, 11));
        engine.format(Command::Italic).unwrap();
        engine.type_text(0, "slanted ").unwrap();

        let mut fresh = reopened(&mut engine);
        while engine.build_rest().unwrap() {}
        while fresh.build_rest().unwrap() {}
        assert!(engine.layout().list == fresh.layout().list);
    }

    #[test]
    fn a_new_font_keeps_the_east_asian_and_complex_script_fonts() {
        let body = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="MS Mincho" w:cs="Arial"/></w:rPr><w:t>Some plain words</w:t></w:r></w:p>"#;
        let mut engine = Engine::open(&crate::docx::sample::docx(body)).unwrap();
        let para = engine.layout().outline.0[0].para.clone();
        engine.select(at(&para, 5), at(&para, 10));
        engine.format(Command::Font("Georgia".to_owned())).unwrap();
        engine.select(at(&para, 16), at(&para, 16));
        engine.format(Command::Font("Verdana".to_owned())).unwrap();
        engine.type_text(0, " typed").unwrap();

        let reopened = reopened(&mut engine);
        let fonts: Vec<(String, Option<Any>, Option<Any>)> = reopened
            .engine
            .doc()
            .story_segments("body")
            .unwrap()
            .into_iter()
            .filter_map(|segment| {
                let docx_edit::SegmentContent::Text(text) = segment.content else { return None };
                let Some(Any::Map(family)) = segment.attributes.get("fontFamily") else { return None };
                Some((text, family.get("ascii").cloned(), family.get("eastAsia").cloned()))
            })
            .collect();
        let font = |name: &str| Some(Any::from(name));
        assert_eq!(
            fonts,
            [
                ("Some ".to_owned(), font("Cambria"), font("MS Mincho")),
                ("plain".to_owned(), font("Georgia"), font("MS Mincho")),
                (" words".to_owned(), font("Cambria"), font("MS Mincho")),
                (" typed".to_owned(), font("Verdana"), font("MS Mincho")),
            ]
        );
    }

    #[test]
    fn formatting_off_and_clearing_colours_survive_saving() {
        let mut engine = open();
        engine.select(at(PLAIN, 2), at(PLAIN, 7));
        engine.format(Command::Bold).unwrap();
        engine.format(Command::Color(Some("#00ff00".to_owned()))).unwrap();
        let mut engine = reopened(&mut engine);
        engine.select(at(PLAIN, 2), at(PLAIN, 7));
        engine.format(Command::Bold).unwrap();
        engine.format(Command::Color(None)).unwrap();

        let shown = marks(&reopened(&mut engine), 2, 7);
        assert!(!shown.bold && shown.color.is_none(), "{shown:?}");
    }

    #[test]
    fn each_formatting_change_is_one_undo_step_that_keeps_the_caret() {
        let mut engine = open();
        engine.select(at(PLAIN, 2), at(PLAIN, 7));
        engine.format(Command::Bold).unwrap();
        engine.format(Command::Align("center")).unwrap();
        let depth = engine.depth();

        assert!(engine.undo(false).unwrap());
        let shown = engine.layout().formatting(&at(PLAIN, 2), &at(PLAIN, 7));
        assert!(shown.marks.bold && shown.look.align.as_deref() != Some("center"), "{shown:?}");
        assert!(engine.undo(false).unwrap());
        assert!(!marks(&engine, 2, 7).bold);
        assert_eq!(engine.depth(), depth - 2);
        assert_eq!(engine.selection(), Some(&(at(PLAIN, 2), at(PLAIN, 7))));
    }

    #[test]
    fn a_collapsed_caret_formats_its_word_or_else_the_text_typed_next() {
        let mut engine = open();
        engine.select(at(PLAIN, 4), at(PLAIN, 4));
        engine.format(Command::Bold).unwrap();
        assert!(marks(&engine, 2, 7).bold);
        assert!(!marks(&engine, 0, 1).bold && !marks(&engine, 8, 9).bold);

        let end = PLAIN_TEXT.len() as u32;
        engine.select(at(PLAIN, end), at(PLAIN, end));
        engine.format(Command::Italic).unwrap();
        assert!(engine.pending().is_some_and(|marks| marks.italic));
        engine.type_text(0, " new").unwrap();
        engine.type_text(1, "w!").unwrap();
        engine.flush().unwrap();

        assert!(marks(&engine, end, end + 4).italic);
        assert!(marks(&engine, end + 5, end + 5).italic, "a character an input method replaced keeps the formatting");
        assert!(!marks(&engine, end - 1, end).italic);
    }

    #[test]
    fn paragraph_formatting_shows_at_the_caret_and_survives_saving() {
        let mut engine = open();
        let mut apply = |para: &str, command: Command| {
            engine.select(at(para, 1), at(para, 1));
            engine.format(command).unwrap();
        };
        apply(PLAIN, Command::Align("right"));
        apply(RUNS, Command::Style("Heading2".to_owned()));
        apply(SPACED, Command::List(List::Bullet));
        apply(LIST_TWO, Command::Indent(true));
        apply(HEADING, Command::Indent(true));

        let check = |engine: &Engine| {
            let look = |para: &str| engine.layout().formatting(&at(para, 1), &at(para, 1)).look;
            assert_eq!(look(PLAIN).align.as_deref(), Some("right"));
            assert_eq!(look(RUNS).style.as_deref(), Some("Heading2"));
            assert_eq!(look(SPACED).list, Some(List::Bullet));
            let level = match property(engine, LIST_TWO, "numPr") {
                Some(Any::Map(numbering)) => numbering.get("ilvl").cloned(),
                other => panic!("{other:?}"),
            };
            assert!(matches!(level, Some(Any::Number(1.)) | Some(Any::BigInt(1))), "{level:?}");
            let indent = property(engine, HEADING, "indentLeft");
            assert!(matches!(indent, Some(Any::Number(720.)) | Some(Any::BigInt(720))), "{indent:?}");
        };
        check(&engine);
        check(&reopened(&mut engine));
    }

    #[test]
    fn new_lists_are_drawn_and_saved_as_the_reopened_document_shows_them() {
        let mut engine = open();
        for (para, list) in [(SPACED, List::Bullet), (PLAIN, List::Numbered)] {
            engine.select(at(para, 1), at(para, 1));
            engine.format(Command::List(list)).unwrap();
        }

        let mut fresh = reopened(&mut engine);
        let list = |engine: &Engine, para: &str| engine.layout().formatting(&at(para, 1), &at(para, 1)).look.list;
        assert_eq!((list(&fresh, PLAIN), list(&fresh, SPACED)), (Some(List::Numbered), Some(List::Bullet)));
        while engine.build_rest().unwrap() {}
        while fresh.build_rest().unwrap() {}
        let markers = |engine: &Engine| -> Vec<(String, String)> {
            engine.layout().list.pages.iter().flat_map(|page| &page.primitives).filter_map(|primitive| match primitive {
                docx_layout::display_list::Primitive::GlyphRun(run) if run.attrs.list_marker == Some(true) => Some((run.attrs.para_id.clone().unwrap_or_default(), run.text.clone())),
                _ => None,
            }).collect()
        };
        assert_eq!(markers(&engine), markers(&fresh));
    }

    #[test]
    fn a_heading_style_with_complex_script_bold_saves() {
        let mut engine = open();
        engine.select(at(PLAIN, 1), at(PLAIN, 1));
        engine.format(Command::Style("Heading1".to_owned())).unwrap();

        let fresh = reopened(&mut engine);
        let shown = fresh.layout().formatting(&at(PLAIN, 1), &at(PLAIN, 1));
        assert_eq!(shown.look.style.as_deref(), Some("Heading1"));
        assert!(shown.marks.bold);
    }

    #[test]
    fn a_list_toggles_off_and_headings_show_their_style_formatting() {
        let mut engine = open();
        let list = |engine: &Engine| engine.layout().formatting(&at(LIST_TWO, 0), &at(LIST_TWO, 0)).look.list;
        assert_eq!(list(&engine), Some(List::Numbered));
        engine.select(at(LIST_TWO, 0), at(LIST_TWO, 0));
        engine.format(Command::List(List::Numbered)).unwrap();
        assert_eq!(list(&engine), None);

        let heading = engine.layout().formatting(&at(HEADING, 3), &at(HEADING, 3)).marks;
        assert!(heading.bold && heading.size == Some(16.), "{heading:?}");
    }
}
