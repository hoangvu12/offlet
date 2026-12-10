use std::ops::Range;

use super::blocks::{Blocks, Edit, Span, common_prefix, common_suffix, cut};
use super::highlight::{self, Token};
use super::parse::{self, Align, Block, Kind, Run, Style};

pub const PICTURE: &str = "\u{FFFC}";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Class {
    Inline,
    Code,
    Solid,
}

pub fn class(kind: &Kind) -> Class {
    match kind {
        Kind::Code { .. } | Kind::Raw | Kind::FrontMatter => Class::Code,
        Kind::Table { .. } | Kind::Image { .. } | Kind::Rule => Class::Solid,
        _ => Class::Inline,
    }
}

fn is_item(kind: &Kind) -> bool {
    matches!(kind, Kind::Bullet | Kind::Numbered(_) | Kind::Task(_))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub kind: Kind,
    pub depth: u8,
    pub spans: Vec<Span>,
    pub text: String,
    pub ordinal: u64,
    pub tokens: Vec<(Range<usize>, Token)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub block: usize,
    pub start: usize,
    pub first: bool,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub anchor: usize,
    pub caret: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Text(Kind),
    Rule,
    Table,
    Image { src: String, alt: String },
}

pub struct Note {
    model: Blocks,
    shown: Vec<Shown>,
    display: String,
    starts: Vec<usize>,
    lines: Vec<Line>,
    solids: Vec<usize>,
    pending: Option<(usize, Style)>,
    restyled: Range<usize>,
}

impl Note {
    pub fn new(source: String) -> Self {
        let mut note = Note { model: Blocks::new(source), shown: Vec::new(), display: String::new(), starts: Vec::new(), lines: Vec::new(), solids: Vec::new(), pending: None, restyled: 0..0 };
        note.rebuild();
        note.restyled = 0..0;
        note
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn markdown(&self) -> &str {
        self.model.to_markdown()
    }

    pub fn revision(&self) -> usize {
        self.model.revision()
    }

    pub fn seal(&mut self) {
        self.model.seal();
    }

    pub fn blocks(&self) -> &[Shown] {
        &self.shown
    }

    pub fn tables_and_images(&self) -> &[usize] {
        &self.solids
    }

    pub fn take_restyled(&mut self) -> Range<usize> {
        std::mem::replace(&mut self.restyled, 0..0)
    }

    pub fn line(&self, index: usize) -> Option<Line> {
        self.lines.get(index).copied()
    }

    pub fn first_line(&self, block: usize) -> usize {
        self.lines.partition_point(|line| line.block < block)
    }

    pub fn locate(&self, offset: usize) -> (usize, usize) {
        let at = self.starts.partition_point(|start| *start <= offset).saturating_sub(1);
        (at, offset.saturating_sub(self.starts[at]).min(self.shown[at].text.len()))
    }

    pub fn offset(&self, at: usize, within: usize) -> usize {
        match self.starts.get(at) {
            Some(start) => start + within.min(self.shown[at].text.len()),
            None => self.display.len(),
        }
    }

    pub fn set_source(&mut self, source: &str) -> bool {
        if source == self.model.to_markdown() {
            return false;
        }
        self.model.replace_source(source);
        self.rebuild();
        self.restyled = 0..0;
        true
    }

    pub fn undo(&mut self, redo: bool) -> Option<Change> {
        let before = self.display.clone();
        if !self.model.undo(redo) {
            return None;
        }
        self.pending = None;
        self.rebuild();
        let p = common_prefix(&before, &self.display);
        let s = common_suffix(&before[p..], &self.display[p..]);
        let caret = self.display.len() - s;
        Some(Change { anchor: caret, caret })
    }

    pub fn typed(&mut self, new: &str) -> Option<Change> {
        if new == self.display {
            return None;
        }
        let p = common_prefix(&self.display, new);
        let s = common_suffix(&self.display[p..], &new[p..]);
        let end = self.display.len() - s;
        let inserted = new[p..new.len() - s].to_string();
        Some(self.replace(p..end, &inserted))
    }

    pub fn replace(&mut self, range: Range<usize>, inserted: &str) -> Change {
        let (b0, o0) = self.locate(range.start);
        let (b1, o1) = self.locate(range.end);
        if b0 == b1 { self.replace_in(b0, o0..o1, inserted) } else { self.replace_across((b0, o0), (b1, o1), inserted) }
    }

    fn replace_in(&mut self, at: usize, range: Range<usize>, inserted: &str) -> Change {
        let shown = &self.shown[at];
        match class(&shown.kind) {
            Class::Inline => {
                let inserted = if matches!(shown.kind, Kind::Heading(_)) { inserted.replace('\n', " ") } else { inserted.to_string() };
                let (style, link) = match self.pending.take() {
                    Some((offset, style)) if offset == self.offset(at, range.start) => (style, None),
                    _ => style_at(&shown.spans, range.start),
                };
                let spans = splice(&shown.spans, range.clone(), &inserted, style, link);
                self.set_spans(at, spans);
                self.at(at, range.start + inserted.len())
            }
            Class::Code => {
                let mut text = shown.text.clone();
                text.replace_range(range.clone(), inserted);
                self.set_spans(at, plain_spans(&text));
                self.at(at, range.start + inserted.len())
            }
            Class::Solid => {
                let typed = inserted.replace(PICTURE, "");
                if !typed.is_empty() {
                    let depth = shown.depth;
                    self.apply(vec![Edit::Insert { at: at + 1, kind: Kind::Paragraph, depth, spans: plain_spans(&typed) }]);
                    return self.at(at + 1, typed.len());
                }
                if range.is_empty() {
                    self.at(at, range.start)
                } else {
                    self.apply(vec![Edit::Remove { at }]);
                    self.at_start_or_end(at)
                }
            }
        }
    }

    fn replace_across(&mut self, (b0, o0): (usize, usize), (b1, o1): (usize, usize), inserted: &str) -> Change {
        let (first, last) = (&self.shown[b0], &self.shown[b1]);
        let tail = if class(&last.kind) == Class::Solid { Vec::new() } else { cut(last.spans.clone(), o1, usize::MAX) };
        let keep_last = class(&last.kind) == Class::Solid && o1 == 0 && !last.text.is_empty();
        let mut edits: Vec<Edit> = (b0 + 1..=b1).rev().filter(|at| !(*at == b1 && keep_last)).map(|at| Edit::Remove { at }).collect();
        let typed = inserted.replace(PICTURE, "");
        let (target, within) = if class(&first.kind) == Class::Solid {
            let mut spans = plain_spans(&typed);
            spans.extend(tail);
            let kind = if class(&last.kind) == Class::Solid { Kind::Paragraph } else { last.kind.clone() };
            let depth = first.depth;
            let replaced = o0 == 0 || first.text.is_empty();
            if replaced {
                edits.push(Edit::Remove { at: b0 });
            }
            let at = if replaced { b0 } else { b0 + 1 };
            if !spans.is_empty() {
                edits.push(Edit::Insert { at, kind, depth, spans });
            }
            (at, typed.len())
        } else {
            let (style, link) = style_at(&first.spans, o0);
            let mut spans = splice(&cut(first.spans.clone(), 0, o0), o0..o0, &typed, style, link);
            spans.extend(tail);
            let spans = if class(&first.kind) == Class::Code { plain_spans(&spans.iter().map(|span| span.text.as_str()).collect::<String>()) } else { tidy(spans) };
            edits.push(Edit::Text { at: b0, spans });
            (b0, o0 + typed.len())
        };
        self.apply(edits);
        self.at(target, within)
    }

    pub fn enter(&mut self, from: usize, to: usize) -> Change {
        let caret = if from == to { from } else { self.replace(from.min(to)..from.max(to), "").caret };
        let (at, within) = self.locate(caret);
        let shown = self.shown[at].clone();
        let depth = shown.depth;
        let edits = match class(&shown.kind) {
            Class::Code if within == shown.text.len() && shown.text.ends_with('\n') => {
                let code = &shown.text[..shown.text.len() - 1];
                vec![Edit::Text { at, spans: plain_spans(code) }, Edit::Insert { at: at + 1, kind: Kind::Paragraph, depth, spans: Vec::new() }]
            }
            Class::Code => return self.replace(caret..caret, "\n"),
            Class::Solid => vec![Edit::Insert { at: at + 1, kind: Kind::Paragraph, depth, spans: Vec::new() }],
            Class::Inline => {
                if let Some(language) = fence(&shown) {
                    self.apply(vec![Edit::Text { at, spans: Vec::new() }, Edit::Retype { at, kind: Kind::Code { language }, depth }]);
                    return self.at(at, 0);
                }
                if shown.text.is_empty() && (is_item(&shown.kind) || shown.kind == Kind::Quote) {
                    let edit = if is_item(&shown.kind) && depth > 0 {
                        Edit::Retype { at, kind: shown.kind.clone(), depth: depth - 1 }
                    } else {
                        Edit::Retype { at, kind: Kind::Paragraph, depth: 0 }
                    };
                    self.apply(vec![edit]);
                    return self.at(at, 0);
                }
                let mut edits = vec![Edit::Split { at, offset: within }];
                if matches!(shown.kind, Kind::Heading(_)) {
                    let plain = if within == 0 { at } else { at + 1 };
                    edits.push(Edit::Retype { at: plain, kind: Kind::Paragraph, depth });
                }
                edits
            }
        };
        self.apply(edits);
        self.at(at + 1, 0)
    }

    pub fn backspace(&mut self, caret: usize) -> Option<Change> {
        let (at, within) = self.locate(caret);
        if within > 0 {
            return None;
        }
        let shown = self.shown[at].clone();
        let edit = match (class(&shown.kind), &shown.kind) {
            (Class::Inline, Kind::Paragraph) => {
                let Some(prev) = at.checked_sub(1).map(|prev| self.shown[prev].clone()) else { return Some(self.at(at, 0)) };
                match (class(&prev.kind), &prev.kind) {
                    (Class::Solid, _) if shown.text.is_empty() => {
                        self.apply(vec![Edit::Remove { at }]);
                        return Some(self.at(at - 1, usize::MAX));
                    }
                    (Class::Solid, Kind::Table { .. }) => return Some(self.at(at - 1, 0)),
                    (Class::Solid, _) => {
                        self.apply(vec![Edit::Remove { at: at - 1 }]);
                        return Some(self.at(at - 1, 0));
                    }
                    _ => {
                        self.apply(vec![Edit::Merge { at }]);
                        return Some(self.at(at - 1, prev.text.len()));
                    }
                }
            }
            (Class::Inline, kind) if is_item(kind) && self.shown.get(at + 1).is_some_and(|next| next.depth > shown.depth) && at > 0 && class(&self.shown[at - 1].kind) == Class::Inline => {
                let joined = self.shown[at - 1].text.len();
                self.apply(vec![Edit::Merge { at }]);
                return Some(self.at(at - 1, joined));
            }
            (Class::Inline, _) => Edit::Retype { at, kind: Kind::Paragraph, depth: if is_item(&shown.kind) { shown.depth } else { 0 } },
            (Class::Code, _) if shown.text.is_empty() => Edit::Retype { at, kind: Kind::Paragraph, depth: shown.depth },
            (Class::Code, _) => return Some(self.at(at, 0)),
            (Class::Solid, _) => {
                self.apply(vec![Edit::Remove { at }]);
                return Some(self.at_start_or_end(at));
            }
        };
        self.apply(vec![edit]);
        Some(self.at(at, 0))
    }

    pub fn delete(&mut self, caret: usize) -> Option<Change> {
        let (at, within) = self.locate(caret);
        let shown = &self.shown[at];
        if within < shown.text.len() {
            return None;
        }
        if class(&shown.kind) == Class::Solid {
            self.apply(vec![Edit::Remove { at }]);
            return Some(self.at_start_or_end(at));
        }
        let Some(next) = self.shown.get(at + 1) else { return Some(self.at(at, within)) };
        let edit = match (class(&shown.kind), class(&next.kind), &next.kind) {
            (Class::Code, _, _) | (_, Class::Solid, Kind::Table { .. }) => return Some(self.at(at, within)),
            (_, Class::Solid, _) => Edit::Remove { at: at + 1 },
            _ => Edit::Merge { at: at + 1 },
        };
        self.apply(vec![edit]);
        Some(self.at(at, within))
    }

    pub fn indent(&mut self, caret: usize, outdent: bool) -> Change {
        let (at, within) = self.locate(caret);
        let shown = &self.shown[at];
        if class(&shown.kind) == Class::Code && !outdent {
            return self.replace(caret..caret, "    ");
        }
        if !is_item(&shown.kind) {
            return self.at(at, within);
        }
        let deepest = at.checked_sub(1).map_or(0, |prev| {
            let prev = &self.shown[prev];
            if is_item(&prev.kind) { prev.depth + 1 } else { prev.depth }
        });
        let depth = if outdent { shown.depth.saturating_sub(1) } else { (shown.depth + 1).min(deepest) };
        if depth == shown.depth {
            return self.at(at, within);
        }
        let kind = match shown.kind {
            Kind::Numbered(_) => {
                let sibling = self.shown[..at].iter().rev().find(|before| before.depth <= depth);
                Kind::Numbered(sibling.filter(|sibling| sibling.depth == depth && matches!(sibling.kind, Kind::Numbered(_))).map_or(1, |sibling| sibling.ordinal + 1))
            }
            ref kind => kind.clone(),
        };
        let end = at + 1 + self.shown[at + 1..].iter().take_while(|child| child.depth > shown.depth).count();
        let mut edits = vec![Edit::Retype { at, kind, depth }];
        edits.extend((at + 1..end).map(|child| {
            let child_depth = if outdent { self.shown[child].depth - 1 } else { self.shown[child].depth + 1 };
            Edit::Retype { at: child, kind: self.shown[child].kind.clone(), depth: child_depth }
        }));
        if outdent {
            edits.reverse();
        }
        self.apply(edits);
        self.at(at, within)
    }

    pub fn shortcut(&mut self, caret: usize, typed: char) -> Option<Change> {
        let (at, within) = self.locate(caret);
        let shown = &self.shown[at];
        if shown.kind != Kind::Paragraph || shown.text[..within].contains('\n') {
            return None;
        }
        let before = &shown.text[..within];
        let depth = shown.depth;
        let kind = match (typed, before) {
            ('-', "--") if shown.text.len() == within => {
                self.apply(vec![
                    Edit::Text { at, spans: Vec::new() },
                    Edit::Retype { at, kind: Kind::Rule, depth },
                    Edit::Insert { at: at + 1, kind: Kind::Paragraph, depth, spans: Vec::new() },
                ]);
                return Some(self.at(at + 1, 0));
            }
            (' ', _) => trigger(before)?,
            _ => return None,
        };
        let rest = cut(shown.spans.clone(), within, usize::MAX);
        self.apply(vec![Edit::Text { at, spans: rest }, Edit::Retype { at, kind, depth }]);
        Some(self.at(at, 0))
    }

    pub fn toggle(&mut self, mark: Mark, from: usize, to: usize) -> Option<Change> {
        let (from, to) = (from.min(to), from.max(to));
        let has = |style: &Style| match mark {
            Mark::Bold => style.bold,
            Mark::Italic => style.italic,
            Mark::Strike => style.strike,
            Mark::Code => style.code,
        };
        let set = move |style: &mut Style, on: bool| match mark {
            Mark::Bold => style.bold = on,
            Mark::Italic => style.italic = on,
            Mark::Strike => style.strike = on,
            Mark::Code => style.code = on,
        };
        if from == to {
            let (at, within) = self.locate(from);
            let mut style = match self.pending {
                Some((offset, style)) if offset == from => style,
                _ => style_at(&self.shown[at].spans, within).0,
            };
            let on = !has(&style);
            set(&mut style, on);
            self.pending = Some((from, style));
            return None;
        }
        let pieces = self.pieces(from, to);
        let on = !pieces.iter().all(|(at, range)| cut(self.shown[*at].spans.clone(), range.start, range.end).iter().all(|span| has(&span.style)));
        self.restyle(pieces, |span| set(&mut span.style, on));
        Some(Change { anchor: from, caret: to })
    }

    pub fn link(&mut self, from: usize, to: usize, href: &str) -> Option<Change> {
        let (from, to) = (from.min(to), from.max(to));
        if from == to {
            return None;
        }
        let href = href.trim();
        let pieces = self.pieces(from, to);
        self.restyle(pieces, |span| span.link = (!href.is_empty()).then(|| href.to_string()));
        Some(Change { anchor: from, caret: to })
    }

    pub fn link_at(&self, offset: usize) -> Option<String> {
        let (at, within) = self.locate(offset);
        let mut start = 0;
        for span in &self.shown[at].spans {
            let end = start + span.text.len();
            if start <= within && within < end {
                return span.link.clone();
            }
            start = end;
        }
        None
    }

    pub fn check(&mut self, at: usize) -> Option<Change> {
        let Kind::Task(done) = self.shown[at].kind else { return None };
        let depth = self.shown[at].depth;
        self.apply(vec![Edit::Retype { at, kind: Kind::Task(!done), depth }]);
        Some(self.at(at, usize::MAX))
    }

    pub fn choose(&mut self, at: usize, query: Range<usize>, choice: Choice) -> Change {
        let shown = &self.shown[at];
        let depth = shown.depth;
        let mut spans = cut(shown.spans.clone(), 0, query.start);
        spans.extend(cut(shown.spans.clone(), query.end, usize::MAX));
        let empty = spans.iter().all(|span| span.text.is_empty());
        let mut edits = vec![Edit::Text { at, spans }];
        let block = match choice {
            Choice::Text(kind) => {
                edits.push(Edit::Retype { at, kind, depth });
                self.apply(edits);
                return self.at(at, query.start);
            }
            Choice::Rule => Kind::Rule,
            Choice::Table => Kind::Table { align: vec![Align::None; 2], rows: vec![vec![cell("Column 1"), cell("Column 2")], vec![Vec::new(), Vec::new()]] },
            Choice::Image { src, alt } => Kind::Image { src, alt },
        };
        let place = if empty {
            edits.push(Edit::Remove { at });
            at
        } else {
            at + 1
        };
        edits.push(Edit::Insert { at: place, kind: block, depth, spans: Vec::new() });
        edits.push(Edit::Insert { at: place + 1, kind: Kind::Paragraph, depth, spans: Vec::new() });
        self.apply(edits);
        self.at(place + 1, 0)
    }

    pub fn edit_cell(&mut self, at: usize, row: usize, column: usize, text: &str) -> Option<Change> {
        let Kind::Table { align, rows } = &self.shown[at].kind else { return None };
        let mut rows = rows.clone();
        let target = rows.get_mut(row)?.get_mut(column)?;
        if plain_of(target) == text {
            return None;
        }
        *target = cell(text);
        let (kind, depth) = (Kind::Table { align: align.clone(), rows }, self.shown[at].depth);
        self.apply(vec![Edit::Retype { at, kind, depth }]);
        Some(self.at(at, 0))
    }

    pub fn copy(&self, from: usize, to: usize) -> String {
        let (from, to) = (from.min(to), from.max(to));
        let model = |offset: usize| {
            let (at, within) = self.locate(offset);
            (at, if class(&self.shown[at].kind) == Class::Solid { 0 } else { within })
        };
        self.model.markdown(model(from), model(to))
    }

    pub fn paste(&mut self, from: usize, to: usize, text: &str) -> Change {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let caret = if from == to { from } else { self.replace(from.min(to)..from.max(to), "").caret };
        let (at, within) = self.locate(caret);
        let blocks = parse::parse(&text);
        let inline = match blocks.as_slice() {
            [] => Some(Vec::new()),
            [block] if block.kind == Kind::Paragraph && !text.trim_end().contains('\n') => {
                let line = text.trim_end_matches('\n');
                let mut spans = plain_spans(&line[..line.len() - line.trim_start().len()]);
                spans.extend(block.runs.iter().map(Span::from));
                spans.extend(plain_spans(&line[line.trim_end().len()..]));
                Some(spans)
            }
            _ => None,
        };
        let shown = &self.shown[at];
        match (class(&shown.kind), inline) {
            (Class::Code | Class::Solid, _) => self.replace(caret..caret, &text),
            (Class::Inline, Some(pasted)) => {
                let length: usize = pasted.iter().map(|span| span.text.len()).sum();
                let mut spans = cut(shown.spans.clone(), 0, within);
                spans.extend(pasted);
                spans.extend(cut(shown.spans.clone(), within, usize::MAX));
                self.set_spans(at, tidy(spans));
                self.at(at, within + length)
            }
            (Class::Inline, None) => {
                let mut edits = Vec::new();
                if within < shown.text.len() {
                    edits.push(Edit::Split { at, offset: within });
                }
                let count = blocks.len();
                for (i, block) in blocks.into_iter().enumerate() {
                    let (kind, depth, spans) = pasted(block);
                    edits.push(Edit::Insert { at: at + 1 + i, kind, depth, spans });
                }
                if within == 0 {
                    edits.push(Edit::Remove { at });
                }
                self.apply(edits);
                let last = if within == 0 { at + count - 1 } else { at + count };
                self.at(last, usize::MAX)
            }
        }
    }

    fn pieces(&self, from: usize, to: usize) -> Vec<(usize, Range<usize>)> {
        let (b0, o0) = self.locate(from);
        let (b1, o1) = self.locate(to);
        (b0..=b1)
            .filter(|at| class(&self.shown[*at].kind) == Class::Inline)
            .map(|at| (at, if at == b0 { o0 } else { 0 }..if at == b1 { o1 } else { self.shown[at].text.len() }))
            .filter(|(_, range)| !range.is_empty())
            .collect()
    }

    fn restyle(&mut self, pieces: Vec<(usize, Range<usize>)>, change: impl Fn(&mut Span)) {
        let edits: Vec<Edit> = pieces
            .into_iter()
            .map(|(at, range)| {
                let spans = &self.shown[at].spans;
                let mut out = cut(spans.clone(), 0, range.start);
                out.extend(cut(spans.clone(), range.start, range.end).into_iter().map(|mut span| {
                    change(&mut span);
                    span
                }));
                out.extend(cut(spans.clone(), range.end, usize::MAX));
                Edit::Text { at, spans: tidy(out) }
            })
            .collect();
        self.apply(edits);
    }

    fn set_spans(&mut self, at: usize, spans: Vec<Span>) {
        let count = self.shown.len();
        self.model.apply(Edit::Text { at, spans: spans.clone() });
        if self.model.blocks().len() != count || self.model.blocks()[at].kind != self.shown[at].kind {
            self.rebuild();
            return;
        }
        let shown = &mut self.shown[at];
        shown.text = text_of(&shown.kind, &spans);
        shown.spans = spans;
        shown.tokens = tokens(&shown.kind, &shown.text);
        let recoloured = class(&shown.kind) == Class::Code;
        self.reindex();
        if recoloured {
            let lines = self.first_line(at)..self.first_line(at + 1);
            self.restyled = hull(std::mem::replace(&mut self.restyled, 0..0), lines);
        }
    }

    fn apply(&mut self, edits: Vec<Edit>) {
        self.pending = None;
        self.model.apply_all(edits);
        self.rebuild();
    }

    fn at(&self, at: usize, within: usize) -> Change {
        let caret = self.offset(at.min(self.shown.len() - 1), within);
        Change { anchor: caret, caret }
    }

    fn at_start_or_end(&self, at: usize) -> Change {
        if at < self.shown.len() { self.at(at, 0) } else { self.at(at, usize::MAX) }
    }

    fn rebuild(&mut self) {
        let model = &self.model;
        let shown = model
            .blocks()
            .iter()
            .enumerate()
            .map(|(at, block)| {
                let spans = model.spans(at);
                let text = text_of(&block.kind, &spans);
                Shown { tokens: tokens(&block.kind, &text), kind: block.kind.clone(), depth: block.depth, spans, text, ordinal: 0 }
            })
            .collect();
        let old = std::mem::replace(&mut self.shown, shown);
        if self.shown.is_empty() {
            self.shown.push(Shown { kind: Kind::Paragraph, depth: 0, spans: Vec::new(), text: String::new(), ordinal: 0, tokens: Vec::new() });
        }
        self.solids = self.shown.iter().enumerate().filter(|(_, shown)| matches!(shown.kind, Kind::Table { .. } | Kind::Image { .. })).map(|(at, _)| at).collect();
        self.reindex();
        let same = old.iter().zip(&self.shown).take_while(|(a, b)| a == b).count();
        let tail = old[same..].iter().rev().zip(self.shown[same..].iter().rev()).take_while(|(a, b)| a == b).count();
        let changed = self.first_line(same)..self.first_line(self.shown.len() - tail);
        self.restyled = hull(std::mem::replace(&mut self.restyled, 0..0), changed);
    }

    fn reindex(&mut self) {
        let mut counters: Vec<Option<u64>> = Vec::new();
        for shown in &mut self.shown {
            let depth = usize::from(shown.depth);
            counters.resize(depth + 1, None);
            if let Kind::Numbered(n) = shown.kind {
                let ordinal = counters[depth].map_or(n, |last| last + 1);
                counters[depth] = Some(ordinal);
                shown.ordinal = ordinal;
            } else if shown.kind != Kind::Paragraph || depth == 0 {
                counters[depth] = None;
            }
        }
        self.display.clear();
        self.starts.clear();
        self.lines.clear();
        for (block, shown) in self.shown.iter().enumerate() {
            if block > 0 {
                self.display.push('\n');
            }
            self.starts.push(self.display.len());
            self.display.push_str(&shown.text);
            let breaks: Vec<usize> = shown.text.match_indices('\n').map(|(at, _)| at).collect();
            let mut start = 0;
            for (i, end) in breaks.iter().copied().chain([shown.text.len()]).enumerate() {
                self.lines.push(Line { block, start, first: i == 0, last: i == breaks.len() });
                start = end + 1;
            }
        }
    }
}

pub fn hull(a: Range<usize>, b: Range<usize>) -> Range<usize> {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.start.min(b.start)..a.end.max(b.end)
    }
}

fn text_of(kind: &Kind, spans: &[Span]) -> String {
    match kind {
        Kind::Image { .. } => PICTURE.to_string(),
        _ => spans.iter().map(|span| span.text.as_str()).collect(),
    }
}

fn tokens(kind: &Kind, text: &str) -> Vec<(Range<usize>, Token)> {
    match kind {
        Kind::Code { language } => highlight::highlight(language, text),
        _ => Vec::new(),
    }
}

fn plain_spans(text: &str) -> Vec<Span> {
    if text.is_empty() { Vec::new() } else { vec![Span { text: text.to_string(), style: Style::default(), link: None }] }
}

pub fn cell(text: &str) -> Vec<Run> {
    if text.is_empty() { Vec::new() } else { vec![Run { text: text.to_string(), source: 0..0, style: Style::default(), link: None }] }
}

pub fn plain_of(cell: &[Run]) -> String {
    cell.iter().map(|run| run.text.as_str()).collect()
}

fn pasted(block: Block) -> (Kind, u8, Vec<Span>) {
    match class(&block.kind) {
        Class::Code => {
            let code: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            let code = code.strip_suffix('\n').unwrap_or(&code);
            let kind = if block.kind == Kind::FrontMatter { Kind::Code { language: "yaml".into() } } else { block.kind };
            (kind, block.depth, plain_spans(code))
        }
        _ => (block.kind, block.depth, block.runs.iter().map(Span::from).collect()),
    }
}

fn style_at(spans: &[Span], at: usize) -> (Style, Option<String>) {
    let mut start = 0;
    for span in spans {
        let end = start + span.text.len();
        if start < at && at < end {
            return (span.style, span.link.clone());
        }
        if at == end && start < end {
            return (Style { code: false, ..span.style }, None);
        }
        start = end;
    }
    (spans.first().map_or_else(Style::default, |span| Style { code: false, ..span.style }), None)
}

fn splice(spans: &[Span], range: Range<usize>, inserted: &str, style: Style, link: Option<String>) -> Vec<Span> {
    let mut out = cut(spans.to_vec(), 0, range.start);
    if !inserted.is_empty() {
        out.push(Span { text: inserted.to_string(), style, link });
    }
    out.extend(cut(spans.to_vec(), range.end, usize::MAX));
    tidy(out)
}

fn tidy(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans.into_iter().filter(|span| !span.text.is_empty()) {
        match out.last_mut() {
            Some(last) if last.style == span.style && last.link == span.link => last.text.push_str(&span.text),
            _ => out.push(span),
        }
    }
    out
}

fn trigger(before: &str) -> Option<Kind> {
    let hashes = before.len() - before.trim_start_matches('#').len();
    Some(match before {
        _ if (1..=6).contains(&hashes) && hashes == before.len() => Kind::Heading(hashes as u8),
        "-" | "*" | "+" => Kind::Bullet,
        "[]" | "[ ]" => Kind::Task(false),
        "[x]" | "[X]" => Kind::Task(true),
        ">" => Kind::Quote,
        _ if before.starts_with("```") && !before[3..].contains(['`', ' ']) => Kind::Code { language: before[3..].to_string() },
        _ => {
            let digits = before.strip_suffix(['.', ')'])?;
            if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Kind::Numbered(digits.parse().ok()?)
        }
    })
}

fn fence(shown: &Shown) -> Option<String> {
    let language = shown.text.strip_prefix("```")?;
    (shown.kind == Kind::Paragraph && !language.contains(['`', ' ', '\n'])).then(|| language.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typing(note: &mut Note, at: usize, text: &str) -> usize {
        let mut caret = at;
        for c in text.chars() {
            if let Some(change) = note.shortcut(caret, c) {
                caret = change.caret;
                continue;
            }
            let mut display = note.display().to_string();
            display.insert(caret, c);
            caret = note.typed(&display).unwrap().caret;
        }
        caret
    }

    fn after_intro(typed: &str) -> String {
        let mut note = Note::new("Intro\n".into());
        let caret = note.enter(5, 5).caret;
        typing(&mut note, caret, typed);
        note.markdown().to_string()
    }

    #[test]
    fn typing_shortcuts_turn_a_paragraph_into_that_block() {
        for (typed, saved) in [
            ("# Title", "# Title\n"),
            ("### Small", "### Small\n"),
            ("- item", "- item\n"),
            ("* item", "- item\n"),
            ("1. first", "1. first\n"),
            ("[] todo", "- [ ] todo\n"),
            ("[x] done", "- [x] done\n"),
            ("> quoted", "> quoted\n"),
            ("``` code", "```\ncode\n```\n"),
            ("---", "---\n"),
        ] {
            assert_eq!(after_intro(typed), format!("Intro\n\n{saved}"), "{typed:?}");
        }
    }

    #[test]
    fn markdown_symbols_typed_mid_text_stay_text() {
        let mut note = Note::new("Intro\n".into());
        typing(&mut note, 5, " # - [] > 1. x");
        assert_eq!(note.markdown(), "Intro # - \\[\\] > 1. x\n");
    }

    #[test]
    fn enter_continues_a_list_and_leaves_it_on_an_empty_item() {
        let mut note = Note::new("- one\n- two\n".into());
        let caret = note.enter(7, 7).caret;
        let caret = typing(&mut note, caret, "three");
        assert_eq!(note.markdown(), "- one\n- two\n- three\n");
        let caret = note.enter(caret, caret).caret;
        let caret = note.enter(caret, caret).caret;
        typing(&mut note, caret, "after");
        assert_eq!(note.markdown(), "- one\n- two\n- three\n\nafter\n");
    }

    #[test]
    fn enter_after_a_heading_starts_a_paragraph() {
        let mut note = Note::new("# Head\n".into());
        let caret = note.enter(4, 4).caret;
        typing(&mut note, caret, "text");
        assert_eq!(note.markdown(), "# Head\n\ntext\n");
    }

    #[test]
    fn backspace_at_a_block_start_unformats_then_merges() {
        let mut note = Note::new("- item\n".into());
        note.backspace(0).unwrap();
        assert_eq!(note.markdown(), "item\n");
        let mut note = Note::new("# Head\n\nbody\n".into());
        note.backspace(5).unwrap();
        assert_eq!(note.markdown(), "# Headbody\n");
        let mut note = Note::new("A\n\n---\n\nB\n".into());
        note.backspace(3).unwrap();
        assert_eq!(note.markdown(), "A\n\nB\n");
    }

    #[test]
    fn tab_nests_a_list_item_under_the_one_before() {
        let mut note = Note::new("- a\n- b\n".into());
        note.indent(2, false);
        assert_eq!(note.markdown(), "- a\n  - b\n");
        note.indent(2, true);
        assert_eq!(note.markdown(), "- a\n- b\n");
        note.indent(0, false);
        assert_eq!(note.markdown(), "- a\n- b\n");
    }

    #[test]
    fn formatting_a_selection_writes_the_files_markers() {
        let mut note = Note::new("Some words here\n\nnext\n".into());
        note.toggle(Mark::Bold, 5, 10).unwrap();
        assert_eq!(note.markdown(), "Some **words** here\n\nnext\n");
        note.toggle(Mark::Bold, 5, 10).unwrap();
        assert_eq!(note.markdown(), "Some words here\n\nnext\n");
        note.link(0, 4, "https://x.y").unwrap();
        assert_eq!(note.markdown(), "[Some](https://x.y) words here\n\nnext\n");
        let mut note = Note::new("ab\n".into());
        assert!(note.toggle(Mark::Italic, 2, 2).is_none());
        typing(&mut note, 2, "cd");
        assert_eq!(note.markdown(), "ab*cd*\n");
    }

    #[test]
    fn typing_after_bold_extends_it_but_not_a_link() {
        let mut note = Note::new("Some **bold** and [link](https://x.y)\n".into());
        typing(&mut note, 9, "er");
        let end = note.display().len();
        typing(&mut note, end, "s");
        assert_eq!(note.markdown(), "Some **bolder** and [link](https://x.y)s\n");
    }

    #[test]
    fn ticking_a_checkbox_flips_one_byte() {
        let mut note = Note::new("- [ ] a\n- [ ] b\n".into());
        note.check(1).unwrap();
        assert_eq!(note.markdown(), "- [ ] a\n- [x] b\n");
    }

    #[test]
    fn a_change_to_the_model_alone_reports_just_the_lines_it_restyled() {
        let mut note = Note::new("Intro\n\n- [ ] a\n- [ ] b\n\n- x\n- y\n\nEnd\n".into());
        note.check(2).unwrap();
        assert_eq!(note.take_restyled(), 2..3);
        assert_eq!(note.take_restyled(), 0..0);
        note.choose(0, 0..0, Choice::Text(Kind::Heading(1)));
        assert_eq!(note.take_restyled(), 0..1);
        note.indent(note.offset(4, 0), false);
        assert_eq!(note.markdown(), "# Intro\n\n- [ ] a\n- [x] b\n\n- x\n  - y\n\nEnd\n");
        assert_eq!(note.take_restyled(), 4..5);
    }

    #[test]
    fn deleting_across_blocks_joins_them() {
        let mut note = Note::new("First para\n\n- item\n\nLast one\n".into());
        let display = note.display().replace("para\nitem\nLast", "");
        note.typed(&display).unwrap();
        assert_eq!(note.markdown(), "First  one\n");
    }

    #[test]
    fn copy_gives_markdown_and_paste_takes_it() {
        let note = Note::new("# Head\n\nSome **bold** text\n\n- a\n".into());
        assert_eq!(note.copy(0, note.display().len()), "# Head\n\nSome **bold** text\n\n- a\n");
        assert_eq!(note.copy(10, 14), "**bold**");
        let mut note = Note::new("Start end\n".into());
        note.paste(6, 6, "**x** ");
        assert_eq!(note.markdown(), "Start **x** end\n");
        let mut note = Note::new("Start\n".into());
        note.paste(5, 5, "## Two\n\n- a\n- b\n");
        assert_eq!(note.markdown(), "Start\n\n## Two\n\n- a\n- b\n");
    }

    #[test]
    fn undo_returns_to_the_opened_bytes() {
        let original = "# Title\n\nPara\n\n- [ ] a\n";
        let mut note = Note::new(original.into());
        typing(&mut note, 4, "xyz");
        note.enter(2, 2);
        note.check(3).unwrap();
        while note.undo(false).is_some() {}
        assert_eq!(note.markdown(), original);
        assert_eq!(note.revision(), 0);
    }

    #[test]
    fn the_slash_menu_retypes_or_inserts() {
        let mut note = Note::new("Intro\n\n/h\n".into());
        let caret = note.choose(1, 0..2, Choice::Text(Kind::Heading(2))).caret;
        typing(&mut note, caret, "Sub");
        assert_eq!(note.markdown(), "Intro\n\n## Sub\n");
        let mut note = Note::new("Intro\n\n/table\n".into());
        note.choose(1, 0..6, Choice::Table);
        assert_eq!(note.markdown(), "Intro\n\n| Column 1 | Column 2 |\n| --- | --- |\n|  |  |\n");
        assert_eq!(note.display(), "Intro\n\n");
    }

    fn outline(markdown: &str) -> Vec<(Kind, u8, String)> {
        Note::new(markdown.into()).blocks().iter().map(|shown| (shown.kind.clone(), shown.depth, shown.text.clone())).collect()
    }

    #[test]
    fn indenting_a_numbered_item_starts_a_list_nested_under_the_one_before() {
        let mut note = Note::new("1. x\n2. y\n3. z\n".into());
        note.indent(note.offset(1, 0), false);
        assert_eq!(note.markdown(), "1. x\n   1. y\n3. z\n");
        assert_eq!(outline(note.markdown()), [(Kind::Numbered(1), 0, "x".into()), (Kind::Numbered(1), 1, "y".into()), (Kind::Numbered(2), 0, "z".into())]);
        assert_eq!(note.blocks().iter().map(|shown| shown.ordinal).collect::<Vec<_>>(), [1, 1, 2]);
        let start = note.offset(1, 0);
        note.indent(start, true);
        assert_eq!(note.markdown(), "1. x\n2. y\n3. z\n");
    }

    #[test]
    fn tab_and_shift_tab_carry_nested_items_along() {
        let cases = [
            ("- a\n- b\n  - c\n    - d\n- e\n", "- a\n  - b\n    - c\n      - d\n- e\n"),
            ("- a\n- b\n    - c\n        - d\n- e\n", "- a\n    - b\n        - c\n            - d\n- e\n"),
            ("- [ ] a\n- [ ] b\n  - [x] c\n- [ ] e\n", "- [ ] a\n  - [ ] b\n    - [x] c\n- [ ] e\n"),
            ("1. a\n2. b\n   1. c\n   2. d\n3. e\n", "1. a\n   1. b\n      1. c\n      2. d\n3. e\n"),
            ("1. a\n   1. x\n2. b\n   1. c\n", "1. a\n   1. x\n   2. b\n      1. c\n"),
        ];
        for (original, indented) in cases {
            let mut note = Note::new(original.into());
            let b = note.blocks().iter().position(|shown| shown.text == "b").unwrap();
            note.indent(note.offset(b, 0), false);
            assert_eq!(note.markdown(), indented, "Tab in {original:?}");
            note.indent(note.offset(b, 0), true);
            assert_eq!(note.markdown(), original, "Shift+Tab in {original:?}");
            note.undo(false);
            assert_eq!(note.markdown(), indented);
            while note.undo(false).is_some() {}
            assert_eq!(note.markdown(), original);
        }
        let mut note = Note::new("1. a\n   1. b\n      1. c\n2. e\n".into());
        note.indent(note.offset(1, 0), true);
        assert_eq!(note.markdown(), "1. a\n2. b\n   1. c\n2. e\n");
        assert_eq!(note.blocks().iter().map(|shown| (shown.depth, shown.ordinal)).collect::<Vec<_>>(), [(0, 1), (0, 2), (1, 1), (0, 3)]);
    }

    #[test]
    fn typing_in_a_code_block_restyles_every_line_of_it() {
        let mut note = Note::new("Intro\n\n```rust\nlet a = 1;\nlet b = 2;\n```\n\nEnd\n".into());
        let start = note.offset(1, 0);
        typing(&mut note, start, "/*");
        assert_eq!(note.take_restyled(), 1..3);
    }

    #[test]
    fn removing_a_list_item_keeps_its_nested_items_at_their_depth() {
        let joined = |source: &str| {
            let mut note = Note::new(source.into());
            let b = note.blocks().iter().position(|shown| shown.text == "b").unwrap();
            let range = note.offset(b - 1, usize::MAX)..note.offset(b, usize::MAX);
            note.replace(range, "");
            note.markdown().to_string()
        };
        let backspaced = |source: &str| {
            let mut note = Note::new(source.into());
            let b = note.blocks().iter().position(|shown| shown.text == "b").unwrap();
            let start = note.offset(b, 0);
            note.backspace(start).unwrap();
            note.markdown().to_string()
        };
        assert_eq!(joined("- a\n- b\n  - c\n- d\n"), "- a\n  - c\n- d\n");
        assert_eq!(backspaced("- a\n- b\n  - c\n- d\n"), "- ab\n  - c\n- d\n");
        assert_eq!(backspaced("- a\n  - x\n- b\n  - c\n"), "- a\n  - xb\n  - c\n");
        assert_eq!(joined("- a\n    - b\n        - c\n    - d\n"), "- a\n    - c\n    - d\n");
        assert_eq!(backspaced("- a\n    - b\n        - c\n    - d\n"), "- ab\n    - c\n    - d\n");
        assert_eq!(outline(&joined("Para\n\n- b\n  - c\n")), [(Kind::Paragraph, 0, "Para".into()), (Kind::Bullet, 0, "c".into())]);
    }

    #[test]
    fn editing_a_table_cell_rewrites_only_the_table() {
        let mut note = Note::new("A\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nB\n".into());
        note.edit_cell(1, 1, 1, "two").unwrap();
        assert_eq!(note.markdown(), "A\n\n| x | y |\n| --- | --- |\n| 1 | two |\n\nB\n");
    }
}
