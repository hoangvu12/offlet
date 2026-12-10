use std::ops::Range;

use super::parse::{self, Block, Kind, Run, Style};
use super::reparse::{self, Edited};
use super::write::{self, House, is_item, line_start};

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

impl From<&Run> for Span {
    fn from(run: &Run) -> Self {
        Span { text: run.text.clone(), style: run.style, link: run.link.clone() }
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Text { at: usize, spans: Vec<Span> },
    Split { at: usize, offset: usize },
    Merge { at: usize },
    Insert { at: usize, kind: Kind, depth: u8, spans: Vec<Span> },
    Remove { at: usize },
    Retype { at: usize, kind: Kind, depth: u8 },
}

pub struct Blocks {
    text: String,
    blocks: Vec<Block>,
    empties: Vec<Empty>,
    placed: Vec<usize>,
    edited: Option<Edited>,
    definitions: bool,
    house: House,
    undo: Vec<Step>,
    redo: Vec<Step>,
    revisions: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Empty {
    at: usize,
    kind: Kind,
    depth: u8,
}

struct Splice {
    at: usize,
    old: String,
    new: String,
}

struct Step {
    splices: Vec<Splice>,
    empties: [Vec<Empty>; 2],
    revision: usize,
    typing: Option<usize>,
}

type Log = Vec<Splice>;

impl Blocks {
    pub fn new(source: String) -> Self {
        let blocks = parse::parse(&source);
        let house = House::detect(&source, &blocks);
        let definitions = reparse::has_definitions(&source);
        Blocks { text: source, blocks, empties: Vec::new(), placed: Vec::new(), edited: None, definitions, house, undo: Vec::new(), redo: Vec::new(), revisions: 0 }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn to_markdown(&self) -> &str {
        &self.text
    }

    pub fn revision(&self) -> usize {
        self.undo.last().map_or(0, |step| step.revision)
    }

    pub fn apply(&mut self, edit: Edit) {
        self.apply_all(vec![edit]);
    }

    pub fn apply_all(&mut self, edits: Vec<Edit>) {
        let empties = self.empties.clone();
        let typing = match edits.as_slice() {
            [Edit::Text { at, .. }] => Some(*at),
            _ => None,
        };
        let mut log = Log::new();
        for edit in edits {
            self.one(edit, &mut log);
        }
        self.record(log, empties, typing);
    }

    pub fn replace_source(&mut self, source: &str) {
        let empties = self.empties.clone();
        let mut log = Log::new();
        let p = common_prefix(&self.text, source);
        let s = common_suffix(&self.text[p..], &source[p..]);
        self.splice(p..self.text.len() - s, &source[p..source.len() - s], &mut log);
        self.empties.clear();
        self.reparse();
        self.record(log, empties, None);
    }

    pub fn seal(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.typing = None;
        }
    }

    pub fn markdown(&self, from: (usize, usize), to: (usize, usize)) -> String {
        if from.0 == to.0 && (from.1 > 0 || to.1 < self.plain(to.0).len()) {
            return self.house.inline(&cut(self.spans(from.0), from.1, to.1), false);
        }
        let mut out = String::new();
        let mut before: Option<&Kind> = None;
        for at in from.0..=to.0 {
            let block = &self.blocks[at];
            let piece = if at == from.0 && from.1 > 0 {
                format!("{}\n", self.house.inline(&cut(self.spans(at), from.1, usize::MAX), false))
            } else if at == to.0 && to.1 < self.plain(at).len() {
                self.house.block("", &block.kind, &cut(self.spans(at), 0, to.1))
            } else if block.source.is_empty() {
                self.house.block("", &block.kind, &[])
            } else {
                let source = &self.text[line_start(&self.text, block.source.start)..block.source.end];
                if source.ends_with('\n') { source.to_string() } else { format!("{source}\n") }
            };
            if before.is_some_and(|before| needs_blank(before, &block.kind)) {
                out.push('\n');
            }
            out.push_str(&piece);
            before = Some(&block.kind);
        }
        out
    }

    fn one(&mut self, edit: Edit, log: &mut Log) {
        match edit {
            Edit::Text { at, spans } => self.set_text(at, &spans, log),
            Edit::Split { at, offset } => {
                let (left, right) = split(self.spans(at), offset);
                let block = &self.blocks[at];
                let kind = match &block.kind {
                    Kind::Task(_) => Kind::Task(false),
                    Kind::Numbered(n) => Kind::Numbered(n + 1),
                    kind => kind.clone(),
                };
                self.insert(at + 1, &kind, block.depth, &right, log);
                self.set_text(at, &left, log);
            }
            Edit::Merge { at } => {
                let mut spans = self.spans(at - 1);
                spans.extend(self.spans(at));
                self.remove(at, log);
                self.set_text(at - 1, &spans, log);
            }
            Edit::Insert { at, kind, depth, spans } => self.insert(at, &kind, depth, &spans, log),
            Edit::Remove { at } => self.remove(at, log),
            Edit::Retype { at, kind, depth } => self.keeping_children(at, at + 1, log, |model, log| model.retype(at, &kind, depth, log)),
        }
    }

    fn record(&mut self, log: Log, empties: Vec<Empty>, typing: Option<usize>) {
        if log.is_empty() && empties == self.empties {
            return;
        }
        self.redo.clear();
        self.revisions += 1;
        let revision = self.revisions;
        match self.undo.last_mut().filter(|last| typing.is_some() && last.typing == typing) {
            Some(last) => {
                last.splices.extend(log);
                last.empties[1] = self.empties.clone();
                last.revision = revision;
            }
            None => self.undo.push(Step { splices: log, empties: [empties, self.empties.clone()], revision, typing }),
        }
    }

    pub fn undo(&mut self, redo: bool) -> bool {
        let Some(step) = (if redo { self.redo.pop() } else { self.undo.pop() }) else { return false };
        if redo {
            for splice in &step.splices {
                self.replace_text(splice.at..splice.at + splice.old.len(), &splice.new);
            }
        } else {
            for splice in step.splices.iter().rev() {
                self.replace_text(splice.at..splice.at + splice.new.len(), &splice.old);
            }
        }
        self.empties = step.empties[usize::from(redo)].clone();
        self.reparse();
        if redo { self.undo.push(step) } else { self.redo.push(step) }
        true
    }

    pub fn spans(&self, at: usize) -> Vec<Span> {
        let block = &self.blocks[at];
        if !is_code_like(&block.kind) {
            return block.runs.iter().map(Span::from).collect();
        }
        let mut text: String = block.runs.iter().map(|run| run.text.as_str()).collect();
        if text.ends_with('\n') {
            text.pop();
        }
        if text.is_empty() { Vec::new() } else { vec![Span { text, style: Style::default(), link: None }] }
    }

    fn plain(&self, at: usize) -> String {
        self.spans(at).iter().map(|span| span.text.as_str()).collect()
    }

    fn reparse(&mut self) {
        let mut previous = std::mem::take(&mut self.blocks);
        let mut index = 0;
        let mut placed = self.placed.iter().peekable();
        previous.retain(|_| {
            let placeholder = placed.next_if_eq(&&index).is_some();
            index += 1;
            !placeholder
        });
        let parsed = match self.edited.take() {
            None => previous,
            Some(edited) => reparse::window(&self.text, previous, edited, self.definitions).unwrap_or_else(|| {
                self.definitions = reparse::has_definitions(&self.text);
                parse::parse(&self.text)
            }),
        };
        let mut parsed = parsed.into_iter();
        let mut blocks = Vec::new();
        for empty in &mut self.empties {
            while blocks.len() < empty.at
                && let Some(block) = parsed.next()
            {
                blocks.push(block);
            }
            empty.at = blocks.len();
            let anchor = blocks.last().map_or(0, |block: &Block| block.source.end);
            blocks.push(Block { kind: empty.kind.clone(), depth: empty.depth, source: anchor..anchor, runs: Vec::new() });
        }
        blocks.extend(parsed);
        self.blocks = blocks;
        self.placed = self.empties.iter().map(|empty| empty.at).collect();
    }

    fn splice(&mut self, range: Range<usize>, new: &str, log: &mut Log) {
        if self.text[range.clone()] == *new {
            return;
        }
        log.push(Splice { at: range.start, old: self.text[range.clone()].to_string(), new: new.to_string() });
        self.replace_text(range, new);
    }

    fn replace_text(&mut self, range: Range<usize>, new: &str) {
        let edited = Edited::new(&self.text, range.clone(), new);
        self.edited = Some(self.edited.take().map_or(edited, |before| before.then(edited)));
        self.text.replace_range(range, new);
    }

    fn is_empty(&self, at: usize) -> bool {
        self.blocks[at].source.is_empty()
    }

    fn prev(&self, at: usize) -> Option<&Block> {
        self.blocks[..at].iter().rev().find(|block| !block.source.is_empty())
    }

    fn next(&self, at: usize) -> Option<&Block> {
        self.blocks.get(at..)?.iter().find(|block| !block.source.is_empty())
    }

    fn container(&self, at: usize, depth: u8) -> String {
        let before: Vec<&Block> = self.blocks[..at].iter().filter(|block| !block.source.is_empty()).collect();
        self.house.container(&self.text, &before, depth)
    }

    fn line_of(&self, at: usize) -> usize {
        line_start(&self.text, self.blocks[at].source.start).max(self.prev(at).map_or(0, |prev| prev.source.end))
    }

    fn gap_has_blank(&self, range: Range<usize>) -> bool {
        self.text[range].contains('\n')
    }

    fn set_text(&mut self, at: usize, spans: &[Span], log: &mut Log) {
        let Block { kind, depth, .. } = self.blocks[at].clone();
        let blank = spans.iter().all(|span| span.text.trim().is_empty());
        if self.is_empty(at) {
            if !blank {
                self.empties.retain(|empty| empty.at != at);
                self.write_new(at, &kind, depth, spans, log);
            }
        } else if blank && is_inline(&kind) {
            self.cut(at, log);
            self.empties.push(Empty { at, kind, depth });
            self.empties.sort_by_key(|empty| empty.at);
            self.reparse();
        } else if !(is_inline(&kind) && self.try_splice(at, spans, log)) {
            self.rewrite_content(at, spans, log);
        }
    }

    fn insert(&mut self, at: usize, kind: &Kind, depth: u8, spans: &[Span], log: &mut Log) {
        for empty in &mut self.empties {
            if empty.at >= at {
                empty.at += 1;
            }
        }
        if is_inline(kind) && spans.iter().all(|span| span.text.trim().is_empty()) {
            self.empties.push(Empty { at, kind: kind.clone(), depth });
            self.empties.sort_by_key(|empty| empty.at);
            self.reparse();
        } else {
            self.write_new(at, kind, depth, spans, log);
        }
    }

    fn write_new(&mut self, at: usize, kind: &Kind, depth: u8, spans: &[Span], log: &mut Log) {
        let container = self.container(at, depth);
        let body = self.house.block(&container, kind, spans);
        self.put(at, kind, &container, body, log);
    }

    fn put(&mut self, at: usize, kind: &Kind, container: &str, body: String, log: &mut Log) {
        let blank = format!("{}\n", container.trim_end());
        let prev = self.prev(at);
        let next = self.next(at);
        let pos = prev.map_or(0, |prev| prev.source.end);
        let open_line = pos > 0 && !self.text[..pos].ends_with('\n');
        let mut piece = String::new();
        if open_line {
            piece.push('\n');
        }
        if prev.is_some_and(|prev| needs_blank(&prev.kind, kind)) {
            piece.push_str(&blank);
        }
        piece.push_str(&body);
        if let Some(next) = next
            && needs_blank(kind, &next.kind)
            && !self.gap_has_blank(pos..line_start(&self.text, next.source.start).max(pos))
        {
            piece.push_str(&blank);
        }
        if open_line {
            piece.pop();
        }
        self.splice(pos..pos, &piece, log);
        self.reparse();
    }

    fn remove(&mut self, at: usize, log: &mut Log) {
        self.keeping_children(at, at, log, |model, log| model.drop_block(at, log));
    }

    fn keeping_children(&mut self, at: usize, first: usize, log: &mut Log, edit: impl Fn(&mut Self, &mut Log)) {
        let depth = self.blocks[at].depth;
        let end = at + 1 + self.blocks[at + 1..].iter().take_while(|block| block.depth > depth).count();
        let children = self.outline(at + 1..end);
        let empties = self.empties.clone();
        let mut trial = Log::new();
        edit(self, &mut trial);
        if self.outline(first..first + children.len()) == children {
            log.extend(trial);
            return;
        }
        for splice in trial.iter().rev() {
            self.replace_text(splice.at..splice.at + splice.new.len(), &splice.old);
        }
        self.empties = empties;
        self.reparse();
        for block in (at + 1..end).rev() {
            self.drop_block(block, log);
        }
        edit(self, log);
        for (i, (kind, depth, spans)) in children.into_iter().enumerate() {
            let place = first + i;
            let deepest = place.checked_sub(1).map_or(0, |above| {
                let above = &self.blocks[above];
                above.depth + u8::from(is_item(&above.kind) || above.kind == Kind::Quote)
            });
            self.insert(place, &kind, depth.min(deepest), &spans, log);
        }
    }

    fn outline(&self, range: Range<usize>) -> Vec<(Kind, u8, Vec<Span>)> {
        range.filter(|at| *at < self.blocks.len()).map(|at| (self.blocks[at].kind.clone(), self.blocks[at].depth, self.spans(at))).collect()
    }

    fn drop_block(&mut self, at: usize, log: &mut Log) {
        let empty = self.is_empty(at);
        if empty {
            self.empties.retain(|empty| empty.at != at);
        } else {
            self.cut(at, log);
        }
        for empty in &mut self.empties {
            if empty.at > at {
                empty.at -= 1;
            }
        }
        self.reparse();
    }

    fn cut(&mut self, at: usize, log: &mut Log) {
        let block = &self.blocks[at];
        let prev = self.prev(at);
        let next = self.next(at + 1);
        let low = prev.map_or(0, |prev| prev.source.end);
        let start = self.line_of(at);
        let end = block.source.end;
        let next_line = next.map(|next| line_start(&self.text, next.source.start).max(end));
        let range = match (prev, next_line) {
            (None, Some(next_line)) => start..next_line,
            (Some(_), Some(next_line)) if self.gap_has_blank(low..start) => start..next_line,
            (Some(_), None) => low..end,
            _ => start..end,
        };
        let mut fill = String::new();
        if let (Some(prev), Some(next), Some(next_line)) = (prev, next, next_line)
            && needs_blank(&prev.kind, &next.kind)
            && !self.gap_has_blank(low..range.start)
            && !self.gap_has_blank(range.end..next_line.max(range.end))
        {
            fill = format!("{}\n", write::enclosing(&self.text, next).trim_end());
        }
        self.splice(range, &fill, log);
    }

    fn content_range(&self, at: usize) -> Range<usize> {
        let block = &self.blocks[at];
        let lead_end = (line_start(&self.text, block.source.start) + write::lead(&self.text, block).len()).max(block.source.start);
        let rest = &self.text[lead_end..block.source.end];
        let skip = |s: &str, f: &dyn Fn(char) -> bool| s.len() - s.trim_start_matches(f).len();
        let mut start = lead_end
            + match &block.kind {
                Kind::Heading(_) => skip(rest, &|c| c == '#'),
                Kind::Bullet | Kind::Task(_) => 1,
                Kind::Numbered(_) => skip(rest, &|c| c.is_ascii_digit()) + 1,
                Kind::Footnote { .. } => rest.find("]:").map_or(0, |at| at + 2),
                _ => 0,
            };
        start += skip(&self.text[start..block.source.end], &|c| c == ' ' || c == '\t');
        if let Kind::Task(_) = block.kind {
            start += 3;
            start += skip(&self.text[start..block.source.end], &|c| c == ' ' || c == '\t');
        }
        let setext = matches!(block.kind, Kind::Heading(_)) && !rest.starts_with('#');
        let body = &self.text[start..block.source.end];
        let mut end = start + if setext { body.find('\n').unwrap_or(body.len()) } else { body.len() };
        end = start + self.text[start..end].trim_end().len();
        if matches!(block.kind, Kind::Heading(_)) && !setext {
            let content = &self.text[start..end];
            let open = content.trim_end_matches('#');
            if open.len() < content.len() && (open.is_empty() || open.ends_with([' ', '\t'])) {
                end = start + open.trim_end().len();
            }
        }
        start..end
    }

    fn try_splice(&mut self, at: usize, spans: &[Span], log: &mut Log) -> bool {
        let block = &self.blocks[at];
        let old = styled_chars(block.runs.iter().map(Span::from).collect::<Vec<_>>().iter());
        let new = styled_chars(spans.iter());
        let p = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let s = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()) - p).take_while(|(a, b)| a == b).count();
        let (q, middle) = (old.len() - s, &new[p..new.len() - s]);
        if p == q && middle.is_empty() {
            return true;
        }
        if middle.iter().any(|(c, style, link)| *c == '\n' || (style, link) != (&middle[0].1, &middle[0].2)) {
            return false;
        }
        let mut first = 0;
        let found = block.runs.iter().find_map(|run| {
            let (start, end) = (first, first + run.text.chars().count());
            first = end;
            let fits = start <= p && q <= end && middle.first().is_none_or(|(_, style, link)| *style == run.style && *link == run.link);
            fits.then_some((run, start))
        });
        let unstyled = middle.iter().all(|(_, style, link)| *style == Style::default() && link.is_none());
        let (from, mut to, code) = match found {
            Some((run, start)) => {
                let byte = |chars: usize| run.text.char_indices().nth(chars - start).map_or(run.text.len(), |(at, _)| at);
                let (Some(from), Some(to)) = (source_offset(&self.text, run, byte(p)), source_offset(&self.text, run, byte(q))) else {
                    return false;
                };
                (from, to, run.style.code)
            }
            None if unstyled && p == q && (p == 0 || p == old.len()) => {
                let content = self.content_range(at);
                let edge = if p == 0 { content.start } else { content.end };
                (edge, edge, false)
            }
            None => return false,
        };
        if q == old.len() {
            to += self.text[to..].len() - self.text[to..].trim_start_matches([' ', '\t']).len();
        }
        let text: String = middle.iter().map(|(c, _, _)| c).collect();
        let insert = if code {
            if text.contains('`') {
                return false;
            }
            text
        } else {
            let line_start = p == 0 || self.text[line_start(&self.text, from)..from].chars().all(|c| c == ' ' || c == '\t' || c == '>');
            write::escape(&text, self.text[..from].chars().next_back(), self.text[to..].chars().next(), line_start, false)
        };
        let (kind, depth, count) = (block.kind.clone(), block.depth, self.blocks.len());
        let mut trial = Log::new();
        self.splice(from..to, &insert, &mut trial);
        self.reparse();
        let after = &self.blocks[at];
        let trim = |chars: &[(char, Style, Option<String>)]| {
            let first = chars.iter().position(|(c, ..)| *c != ' ').unwrap_or(chars.len());
            let last = chars.iter().rposition(|(c, ..)| *c != ' ').map_or(first, |last| last + 1);
            chars[first..last].to_vec()
        };
        if self.blocks.len() == count && after.kind == kind && after.depth == depth && trim(&styled_chars(after.runs.iter().map(Span::from).collect::<Vec<_>>().iter())) == trim(&new) {
            log.extend(trial);
            return true;
        }
        for splice in trial.iter().rev() {
            self.replace_text(splice.at..splice.at + splice.new.len(), &splice.old);
        }
        self.reparse();
        false
    }

    fn rewrite_content(&mut self, at: usize, spans: &[Span], log: &mut Log) {
        let block = &self.blocks[at];
        if is_code_like(&block.kind) {
            let code: String = spans.iter().map(|span| span.text.as_str()).collect();
            let (range, prefix, first_prefixed) = match (block.runs.first(), block.runs.last()) {
                (Some(first), Some(last)) => {
                    let range = first.source.start..last.source.end;
                    let prefix = &self.text[line_start(&self.text, range.start)..range.start];
                    let prefix = if prefix.trim_start_matches([' ', '\t', '>']).is_empty() { prefix } else { "" };
                    (range, prefix, false)
                }
                _ => {
                    let source = &self.text[block.source.clone()];
                    let pos = block.source.start + source.find('\n').map_or(source.len(), |newline| newline + 1);
                    (pos..pos, write::lead(&self.text, block), true)
                }
            };
            let mut new = String::new();
            if !code.is_empty() {
                for (i, line) in code.split('\n').enumerate() {
                    if i > 0 || first_prefixed {
                        new.push_str(prefix);
                    }
                    new.push_str(line);
                    new.push('\n');
                }
            }
            if !range.is_empty() && !self.text[range.clone()].ends_with('\n') {
                new.pop();
            }
            self.splice(range, &new, log);
        } else if is_inline(&block.kind) {
            let range = self.content_range(at);
            let cont = write::blanked(&self.text[line_start(&self.text, range.start)..range.start]);
            let mut new = self.house.inline(spans, false).replace('\n', &format!("\n{cont}"));
            if range.is_empty() && !self.text[..range.start].ends_with([' ', '\t']) {
                new.insert(0, ' ');
            }
            self.splice(range, &new, log);
        } else {
            let (kind, depth) = (block.kind.clone(), block.depth);
            self.rewrite(at, &kind, depth, spans, log);
            return;
        }
        self.reparse();
    }

    fn separators(&self, at: usize, kind: &Kind, container: &str) -> (String, String) {
        let blank = format!("{}\n", container.trim_end());
        let start = self.line_of(at);
        let end = self.blocks[at].source.end;
        let before = self.prev(at).filter(|prev| needs_blank(&prev.kind, kind) && !self.gap_has_blank(prev.source.end..start));
        let after = self.next(at + 1).filter(|next| needs_blank(kind, &next.kind) && !self.gap_has_blank(end..line_start(&self.text, next.source.start).max(end)));
        (before.map(|_| blank.clone()).unwrap_or_default(), after.map(|_| blank).unwrap_or_default())
    }

    fn rewrite(&mut self, at: usize, kind: &Kind, depth: u8, spans: &[Span], log: &mut Log) {
        let container = self.container(at, depth);
        let mut body = self.house.block(&container, kind, spans);
        let (start, end) = (self.line_of(at), self.blocks[at].source.end);
        if !self.text[start..end].ends_with('\n') {
            body.pop();
        }
        let (before, after) = self.separators(at, kind, &container);
        self.splice(start..end, &format!("{before}{body}{after}"), log);
        self.reparse();
    }

    fn retype(&mut self, at: usize, kind: &Kind, depth: u8, log: &mut Log) {
        let block = self.blocks[at].clone();
        if self.is_empty(at) {
            self.empties.retain(|empty| empty.at != at);
            if is_inline(kind) {
                self.empties.push(Empty { at, kind: kind.clone(), depth });
                self.empties.sort_by_key(|empty| empty.at);
                self.reparse();
            } else {
                self.reparse();
                self.insert(at, kind, depth, &[], log);
            }
            return;
        }
        let content = self.content_range(at);
        if let (Kind::Task(_), Kind::Task(done)) = (&block.kind, kind)
            && depth == block.depth
        {
            let marker = &self.text[block.source.start..content.start];
            if let Some(open) = marker.rfind('[') {
                let at = block.source.start + open + 1;
                self.splice(at..at + 1, if *done { "x" } else { " " }, log);
                self.reparse();
            }
            return;
        }
        let one_line = is_inline(&block.kind)
            && is_inline(kind)
            && !self.house.setext(kind)
            && !self.text[content.clone()].contains('\n')
            && self.text[content.end..block.source.end].trim().is_empty();
        if !one_line {
            let spans = self.spans(at);
            self.rewrite(at, kind, depth, &spans, log);
            return;
        }
        let container = self.container(at, depth);
        let (before, after) = self.separators(at, kind, &container);
        self.splice(block.source.end..block.source.end, &after, log);
        self.splice(self.line_of(at)..content.start, &format!("{before}{container}{}", self.house.marker(kind)), log);
        self.reparse();
    }
}

fn is_inline(kind: &Kind) -> bool {
    matches!(kind, Kind::Paragraph | Kind::Heading(_) | Kind::Bullet | Kind::Numbered(_) | Kind::Task(_) | Kind::Quote | Kind::Footnote { .. })
}

fn is_code_like(kind: &Kind) -> bool {
    matches!(kind, Kind::Code { .. } | Kind::Raw | Kind::FrontMatter)
}

fn needs_blank(before: &Kind, after: &Kind) -> bool {
    !(is_item(before) && is_item(after))
}

fn split(spans: Vec<Span>, offset: usize) -> (Vec<Span>, Vec<Span>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut at = 0;
    for span in spans {
        let end = at + span.text.len();
        if end <= offset {
            left.push(span);
        } else if at >= offset {
            right.push(span);
        } else {
            let cut = offset - at;
            left.push(Span { text: span.text[..cut].to_string(), ..span.clone() });
            right.push(Span { text: span.text[cut..].to_string(), ..span });
        }
        at = end;
    }
    (left, right)
}

pub fn cut(spans: Vec<Span>, from: usize, to: usize) -> Vec<Span> {
    let (_, right) = split(spans, from);
    split(right, to.saturating_sub(from)).0
}

pub fn common_prefix(a: &str, b: &str) -> usize {
    let mut n = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while !a.is_char_boundary(n) || !b.is_char_boundary(n) {
        n -= 1;
    }
    n
}

pub fn common_suffix(a: &str, b: &str) -> usize {
    let mut n = a.bytes().rev().zip(b.bytes().rev()).take_while(|(x, y)| x == y).count();
    while !a.is_char_boundary(a.len() - n) || !b.is_char_boundary(b.len() - n) {
        n -= 1;
    }
    n
}

fn styled_chars<'a>(spans: impl Iterator<Item = &'a Span>) -> Vec<(char, Style, Option<String>)> {
    spans.flat_map(|span| span.text.chars().map(move |c| (c, span.style, span.link.clone()))).collect()
}

fn source_offset(text: &str, run: &Run, at: usize) -> Option<usize> {
    let source = &text[run.source.clone()];
    if run.style.code {
        let ticks = source.len() - source.trim_start_matches('`').len();
        let inner = source.get(ticks..source.len().checked_sub(ticks)?)?;
        let pad = if inner == run.text { 0 } else if inner.get(1..inner.len().checked_sub(1)?) == Some(run.text.as_str()) { 1 } else { return None };
        return Some(run.source.start + ticks + pad + at);
    }
    let (mut ti, mut si) = (0, 0);
    while ti < at {
        let c = run.text[ti..].chars().next()?;
        let rest = &source[si..];
        if let Some(len) = write::entity_len(rest) {
            si += len;
        } else if rest.starts_with(c) {
            si += c.len_utf8();
        } else if rest.starts_with('\\') && rest[1..].starts_with(c) {
            si += 1 + c.len_utf8();
        } else if c == ' ' || c == '\n' {
            let newline = rest.find('\n')?;
            if !rest[..newline].chars().all(|x| x == ' ' || x == '\t' || x == '\\') {
                return None;
            }
            si += newline + 1;
            si += source[si..].len() - source[si..].trim_start_matches([' ', '\t', '>']).len();
        } else {
            return None;
        }
        ti += c.len_utf8();
    }
    Some(run.source.start + si)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::doc;

    fn styled(text: &str, style: Style) -> Span {
        Span { text: text.into(), style, link: None }
    }

    fn plain(text: &str) -> Span {
        styled(text, Style::default())
    }

    fn bold(text: &str) -> Span {
        styled(text, Style { bold: true, ..Style::default() })
    }

    fn italic(text: &str) -> Span {
        styled(text, Style { italic: true, ..Style::default() })
    }

    fn edited(text: &str, edits: impl IntoIterator<Item = Edit>) -> String {
        let mut model = Blocks::new(text.into());
        for edit in edits {
            model.apply(edit);
        }
        model.to_markdown().to_string()
    }

    fn block_text(model: &Blocks, at: usize) -> String {
        model.spans(at).iter().map(|span| span.text.as_str()).collect()
    }

    fn shape(model: &Blocks) -> Vec<(Kind, u8, String)> {
        model.blocks().iter().enumerate().map(|(at, block)| (block.kind.clone(), block.depth, block_text(model, at))).collect()
    }

    fn reshape(text: &str) -> Vec<(Kind, u8, String)> {
        shape(&Blocks::new(text.into()))
    }

    fn text(at: usize, spans: Vec<Span>) -> Edit {
        Edit::Text { at, spans }
    }

    fn insert(at: usize, kind: Kind, depth: u8, text: &str) -> Edit {
        Edit::Insert { at, kind, depth, spans: vec![plain(text)] }
    }

    fn retype(at: usize, kind: Kind, depth: u8) -> Edit {
        Edit::Retype { at, kind, depth }
    }

    const FRAGMENTS: [&str; 18] = [
        "# Title #\n",
        "Setext\n======\n",
        "Para one\nwrapped *line* with `code` and [a link](https://x.y \"t\")\n",
        "* star\n* list\n    + nested plus\n        1) deep\n",
        "1. one\n2. two\n\n   loose para\n",
        "- [ ] todo\n- [x] done\n",
        "> quote\n> > nested\n>\n> - in quote\n",
        "| a | b |\n|:-|-:|\n| 1 | **2** |\n",
        "<div align=\"center\">\n  <img src=\"x.png\">\n</div>\n",
        "```rust\nfn x() {}\n```\n",
        "~~~~\ncode ~~~\n~~~~\n",
        "    indented\n",
        "Trailing spaces  \nhard break\\\nand a tab\t\n",
        "[^1]: footnote\n",
        "***\n",
        "![img](p.png)\n",
        "[ref]: https://x.y\n",
        "Tiêu đề 🎉 &amp; \\* escaped\n",
    ];

    fn generated() -> Vec<String> {
        let mut documents = Vec::new();
        for (n, separator) in ["\n", "\n\n", "  \n\n\n"].into_iter().enumerate() {
            let mut text = "---\ntitle: x\ntags: [a, b]\n---\n".to_string();
            for (i, fragment) in FRAGMENTS.iter().cycle().skip(n * 5).take(FRAGMENTS.len()).enumerate() {
                if i > 0 {
                    text.push_str(separator);
                }
                text.push_str(fragment);
            }
            documents.push(text.clone());
            text.pop();
            documents.push(text);
        }
        documents
    }

    fn bytes(text: &str, endings: &[&str], encoding: &str) -> Vec<u8> {
        let mut out = String::new();
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push_str(endings[(i - 1) % endings.len()]);
            }
            out.push_str(line);
        }
        match encoding {
            "utf-8" => out.into_bytes(),
            "bom" => [b"\xEF\xBB\xBF", out.as_bytes()].concat(),
            _ => "\u{FEFF}".encode_utf16().chain(out.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        }
    }

    fn files() -> Vec<Vec<u8>> {
        let mut files = Vec::new();
        for text in generated() {
            for endings in [&["\n"][..], &["\r\n"], &["\r\n", "\n", "\n"]] {
                for encoding in ["utf-8", "bom", "utf-16"] {
                    files.push(bytes(&text, endings, encoding));
                }
            }
        }
        files
    }

    #[test]
    fn unedited_files_save_byte_for_byte() {
        for file in files() {
            let source = doc::read(&file, "t.md").unwrap();
            let model = Blocks::new(source.text.clone());
            assert!(model.blocks().len() >= FRAGMENTS.len(), "{:?}", source.text);
            assert_eq!(doc::encode(model.to_markdown(), &source), file, "{:?}", source.text);
        }
    }

    #[test]
    fn undoing_every_edit_restores_the_original_bytes() {
        for file in files() {
            let source = doc::read(&file, "t.md").unwrap();
            let mut model = Blocks::new(source.text.clone());
            let last = model.blocks().len() - 1;
            let edits = [
                Edit::Remove { at: last },
                Edit::Split { at: 3, offset: 4 },
                text(1, vec![plain("Changed "), bold("title")]),
                Edit::Merge { at: 4 },
                insert(2, Kind::Bullet, 0, "new item"),
                retype(5, Kind::Quote, 0),
                insert(0, Kind::Paragraph, 0, ""),
            ];
            let count = edits.len();
            for edit in edits {
                model.apply(edit);
            }
            let changed = model.to_markdown().to_string();
            assert_ne!(changed, source.text);
            for _ in 0..count {
                assert!(model.undo(false));
            }
            assert!(!model.undo(false));
            assert_eq!(model.revision(), 0);
            assert_eq!(doc::encode(model.to_markdown(), &source), file, "{changed:?}");
            while model.undo(true) {}
            assert_eq!(model.to_markdown(), changed);
        }
    }

    fn sources(model: &Blocks) -> Vec<(Kind, u8, String)> {
        let without_offsets = |kind: &Kind| match kind {
            Kind::Table { align, .. } => Kind::Table { align: align.clone(), rows: Vec::new() },
            kind => kind.clone(),
        };
        model.blocks().iter().map(|block| (without_offsets(&block.kind), block.depth, model.to_markdown()[block.source.clone()].to_string())).collect()
    }

    #[test]
    fn editing_any_block_or_removing_a_childless_one_leaves_the_others_byte_identical() {
        for document in generated() {
            let original = Blocks::new(document.clone());
            let before = sources(&original);
            for at in 0..before.len() {
                let has_children = before.get(at + 1).is_some_and(|next| next.1 > before[at].1);
                let mut removed = Blocks::new(document.clone());
                removed.apply(Edit::Remove { at });
                let mut expected = before.clone();
                expected.remove(at);
                if !has_children {
                    assert_eq!(sources(&removed), expected, "removing {at} from {document:?}");
                }

                if !is_inline(&before[at].0) || block_text(&original, at).is_empty() {
                    continue;
                }
                let mut model = Blocks::new(document.clone());
                let mut spans = model.spans(at);
                spans.push(plain(" edited"));
                model.apply(text(at, spans));
                let after = sources(&model);
                assert_eq!(after.len(), before.len(), "editing {at} in {document:?}");
                for (i, (old, new)) in before.iter().zip(&after).enumerate() {
                    if i == at {
                        assert_eq!((&new.0, new.1), (&old.0, old.1));
                        assert_eq!(block_text(&model, at), format!("{} edited", block_text(&original, at)), "{:?}", model.to_markdown());
                    } else {
                        assert_eq!(new, old, "editing {at} in {document:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn fixing_a_typo_changes_only_that_text() {
        let original = "# Title\n\nSome teh text\nwrapped [link][r] and ![pic](p.png)\n\n- a\n\n[r]: https://x.y\n";
        let mut model = Blocks::new(original.into());
        let spans: Vec<Span> = model.spans(1).into_iter().map(|span| Span { text: span.text.replace("teh", "the"), ..span }).collect();
        model.apply(text(1, spans));
        assert_eq!(model.to_markdown(), original.replace("teh", "the"));
    }

    #[test]
    fn typing_follows_the_style_of_the_run_it_extends() {
        assert_eq!(edited("Some **bold** text\n", [text(0, vec![plain("Some "), bold("bolder"), plain(" text")])]), "Some **bolder** text\n");
        assert_eq!(edited("Some **bold** text\n", [text(0, vec![plain("Some "), bold("bold"), plain("er text")])]), "Some **bold**er text\n");
        assert_eq!(edited("Call `foo` now\n", [text(0, vec![plain("Call "), styled("foo()", Style { code: true, ..Style::default() }), plain(" now")])]), "Call `foo()` now\n");
        assert_eq!(edited("word\n\nnext\n", [text(0, vec![plain("word ")]), text(0, vec![plain("word n")])]), "word n\n\nnext\n");
        assert_eq!(edited("Some **bold**\n", [text(0, vec![plain("Some "), bold("bold"), plain(" text")])]), "Some **bold** text\n");
        let link = Span { text: "a".into(), style: Style::default(), link: Some("https://x.y".into()) };
        assert_eq!(edited("See [a](https://x.y \"t\")\n", [text(0, vec![plain("See "), link.clone(), plain(" more")])]), "See [a](https://x.y \"t\") more\n");
        assert_eq!(edited("[a](https://x.y \"t\") b\n", [text(0, vec![plain("# "), link, plain(" b")])]), "\\# [a](https://x.y \"t\") b\n");
    }

    #[test]
    fn restyled_text_uses_the_files_emphasis_markers() {
        let original = "A __b__ c _d_\n\nplain words\n\nlast\n";
        assert_eq!(edited(original, [text(1, vec![italic("plain"), plain(" "), bold("words")])]), "A __b__ c _d_\n\n_plain_ __words__\n\nlast\n");
        assert_eq!(edited("x\n\nplain words\n", [text(1, vec![italic("plain"), plain(" "), bold("words")])]), "x\n\n*plain* **words**\n");
        assert_eq!(edited("x\n", [text(0, vec![bold("a "), styled("b", Style { bold: true, italic: true, ..Style::default() }), plain(" c")])]), "**a *b*** c\n");
    }

    #[test]
    fn typed_markdown_symbols_are_escaped() {
        let mut model = Blocks::new("Para\n\nnext\n".into());
        model.apply(text(0, vec![plain("# not a heading, 1. or *star* <b> [x] snake_case _x_")]));
        assert_eq!(model.to_markdown(), "\\# not a heading, 1. or \\*star\\* \\<b> \\[x\\] snake_case \\_x\\_\n\nnext\n");
        assert_eq!(shape(&model)[0], (Kind::Paragraph, 0, "# not a heading, 1. or *star* <b> [x] snake_case _x_".into()));
        for typed in ["- item", "1. item", "> quote", "```", "---", "+ x", "2) y"] {
            let mut model = Blocks::new("Para\n".into());
            model.apply(text(0, vec![plain(typed)]));
            assert_eq!(shape(&model), [(Kind::Paragraph, 0, typed.to_string())], "{:?}", model.to_markdown());
        }
    }

    #[test]
    fn split_makes_a_sibling_of_the_same_kind() {
        assert_eq!(edited("- one\n- two\n\nPara\n", [Edit::Split { at: 0, offset: 2 }]), "- on\n- e\n- two\n\nPara\n");
        assert_eq!(edited("First para\n\nSecond\n", [Edit::Split { at: 0, offset: 5 }]), "First\n\npara\n\nSecond\n");
        assert_eq!(edited("1. one\n2. two\n", [Edit::Split { at: 1, offset: 3 }, text(2, vec![plain("three")])]), "1. one\n2. two\n3. three\n");
        assert_eq!(edited("- [x] done\n", [Edit::Split { at: 0, offset: 4 }, text(1, vec![plain("next")])]), "- [x] done\n- [ ] next\n");
    }

    #[test]
    fn an_empty_block_lives_in_the_model_until_it_has_text() {
        let mut model = Blocks::new("A\n\nB\n".into());
        model.apply(Edit::Split { at: 0, offset: 1 });
        assert_eq!(model.to_markdown(), "A\n\nB\n");
        assert_eq!(shape(&model), [(Kind::Paragraph, 0, "A".into()), (Kind::Paragraph, 0, String::new()), (Kind::Paragraph, 0, "B".into())]);
        model.apply(text(1, vec![plain("new")]));
        assert_eq!(model.to_markdown(), "A\n\nnew\n\nB\n");
        model.apply(text(1, Vec::new()));
        assert_eq!(model.to_markdown(), "A\n\nB\n");
        assert_eq!(model.blocks().len(), 3);
        model.apply(Edit::Remove { at: 1 });
        assert_eq!(shape(&model), [(Kind::Paragraph, 0, "A".into()), (Kind::Paragraph, 0, "B".into())]);
    }

    #[test]
    fn merge_joins_a_block_onto_the_one_before() {
        assert_eq!(edited("- one\n- two\n- three\n", [Edit::Merge { at: 1 }]), "- onetwo\n- three\n");
        assert_eq!(edited("# Head\n\nbody\n\nlast\n", [Edit::Merge { at: 1 }]), "# Headbody\n\nlast\n");
    }

    #[test]
    fn inserted_blocks_take_the_files_markers_and_spacing() {
        assert_eq!(edited("A\n\nC\n", [insert(1, Kind::Paragraph, 0, "B")]), "A\n\nB\n\nC\n");
        assert_eq!(edited("* a\n* c\n", [insert(1, Kind::Bullet, 0, "b")]), "* a\n* b\n* c\n");
        assert_eq!(edited("1. a\n2. b\n", [insert(1, Kind::Bullet, 1, "x")]), "1. a\n   - x\n2. b\n");
        assert_eq!(edited("- a\n    - b\n- c\n", [insert(3, Kind::Bullet, 1, "d")]), "- a\n    - b\n- c\n    - d\n");
        assert_eq!(edited("A\n\nB", [insert(2, Kind::Paragraph, 0, "C")]), "A\n\nB\n\nC");
        let numbered = edited("Para\n- b\n", [insert(1, Kind::Numbered(1), 0, "n")]);
        assert_eq!(numbered, "Para\n\n1. n\n- b\n");
        assert_eq!(reshape(&numbered), [(Kind::Paragraph, 0, "Para".into()), (Kind::Numbered(1), 0, "n".into()), (Kind::Bullet, 0, "b".into())]);
        assert_eq!(
            edited("x\n\n~~~\ncode\n~~~\n", [Edit::Insert { at: 1, kind: Kind::Code { language: "js".into() }, depth: 0, spans: vec![plain("a\n~~~")] }]),
            "x\n\n~~~~js\na\n~~~\n~~~~\n\n~~~\ncode\n~~~\n"
        );
        let quoted = edited("> a\n> > b\n", [insert(1, Kind::Quote, 1, "x")]);
        assert_eq!(quoted, "> a\n>\n> > x\n>\n> > b\n");
        assert_eq!(reshape(&quoted), [(Kind::Quote, 0, "a".into()), (Kind::Quote, 1, "x".into()), (Kind::Quote, 1, "b".into())]);
    }

    #[test]
    fn removing_a_block_keeps_one_separator() {
        assert_eq!(edited("A\n\nB\n\nC\n", [Edit::Remove { at: 1 }]), "A\n\nC\n");
        assert_eq!(edited("- a\n- b\n- c\n", [Edit::Remove { at: 1 }]), "- a\n- c\n");
        assert_eq!(edited("A\n\nB\n", [Edit::Remove { at: 1 }]), "A\n");
        assert_eq!(edited("A\n\nB\n", [Edit::Remove { at: 0 }]), "B\n");
        let joined = edited("Para\n- b\n2) c\n", [Edit::Remove { at: 1 }]);
        assert_eq!(joined, "Para\n\n2) c\n");
        assert_eq!(reshape(&joined), [(Kind::Paragraph, 0, "Para".into()), (Kind::Numbered(2), 0, "c".into())]);
    }

    #[test]
    fn retyping_rewrites_only_the_marker() {
        assert_eq!(edited("A\n\nB *b*\n", [retype(1, Kind::Heading(2), 0)]), "A\n\n## B *b*\n");
        assert_eq!(edited("- a\n- b\n", [retype(1, Kind::Task(false), 0)]), "- a\n- [ ] b\n");
        assert_eq!(edited("* [ ] a\n", [retype(0, Kind::Task(true), 0)]), "* [x] a\n");
        assert_eq!(edited("- a\n- b\n", [retype(1, Kind::Bullet, 1)]), "- a\n  - b\n");
        assert_eq!(edited("- a\n- b\n- c\n", [retype(1, Kind::Paragraph, 0)]), "- a\n\nb\n\n- c\n");
        assert_eq!(edited("A\n\n## B\n", [retype(1, Kind::Quote, 0)]), "A\n\n> B\n");
        assert_eq!(edited("A\n\nlet x = 1;\n", [retype(1, Kind::Code { language: "rust".into() }, 0)]), "A\n\n```rust\nlet x = 1;\n```\n");
        assert_eq!(edited("~~~\nx\n~~~\n\nlet\n", [retype(1, Kind::Code { language: String::new() }, 0)]), "~~~\nx\n~~~\n\n~~~\nlet\n~~~\n");
        assert_eq!(edited("Title\n=====\n\nbody\n", [retype(1, Kind::Heading(2), 0)]), "Title\n=====\n\nbody\n----\n");
        assert_eq!(edited("A\n\nwrapped\nline\n", [retype(1, Kind::Heading(1), 0)]), "A\n\n# wrapped line\n");
    }

    #[test]
    fn code_edits_keep_the_fence_and_indent() {
        assert_eq!(edited("```\nold\n```\n\nafter\n", [text(0, vec![plain("new\nlines")])]), "```\nnew\nlines\n```\n\nafter\n");
        assert_eq!(edited("1. x\n   ```\n   a\n   ```\n", [text(1, vec![plain("a\nb")])]), "1. x\n   ```\n   a\n   b\n   ```\n");
        assert_eq!(edited("```\n```\n", [text(0, vec![plain("a")])]), "```\na\n```\n");
        assert_eq!(edited("<div>\nhi\n</div>\n", [text(0, vec![plain("<div>\nbye\n</div>")])]), "<div>\nbye\n</div>\n");
    }

    #[test]
    fn edits_save_with_the_files_line_endings_and_encoding() {
        let file = bytes("A\n\nB\n", &["\r\n"], "bom");
        let source = doc::read(&file, "t.md").unwrap();
        let mut model = Blocks::new(source.text.clone());
        model.apply(insert(2, Kind::Paragraph, 0, "C"));
        model.apply(text(0, vec![plain("A!")]));
        assert_eq!(doc::encode(model.to_markdown(), &source), bytes("A!\n\nB\n\nC\n", &["\r\n"], "bom"));
    }

    #[test]
    fn typing_in_one_block_is_one_undo_step() {
        let mut model = Blocks::new("a\n\nb\n".into());
        for typed in ["ab", "abc", "abcd"] {
            model.apply(text(0, vec![plain(typed)]));
        }
        let typed = model.revision();
        model.apply(text(1, vec![plain("bx")]));
        assert_ne!(model.revision(), typed);
        assert!(model.undo(false));
        assert_eq!(model.revision(), typed);
        assert_eq!(model.to_markdown(), "abcd\n\nb\n");
        assert!(model.undo(false));
        assert_eq!(model.to_markdown(), "a\n\nb\n");
        assert_eq!(model.revision(), 0);
        assert!(model.undo(true));
        assert_eq!(model.revision(), typed);
        model.apply(text(0, vec![plain("abcde")]));
        assert_ne!(model.revision(), typed);
    }

    const TYPED: [&str; 22] = [
        "x", " ", "\n", "\n\n", "```", "~~~\n", "- ", "> ", "1. ", "===", "\n---\n", "[ref]: u\n", "[^1]: n\n", "<!--", "-->", "|", "    ", "*", "`", "\\", "# ", "<div>\n",
    ];

    fn reparse_documents() -> Vec<String> {
        let without_definitions = generated().into_iter().map(|text| text.replace("[^1]: footnote\n", "").replace("[ref]: https://x.y\n", ""));
        generated().into_iter().chain(without_definitions).collect()
    }

    fn written(model: &Blocks) -> Vec<Block> {
        model.blocks().iter().filter(|block| !(block.source.is_empty() && block.runs.is_empty())).cloned().collect()
    }

    fn parsed(text: &str) -> Vec<Block> {
        written(&Blocks::new(text.into()))
    }

    fn boundaries(text: &str) -> Vec<usize> {
        text.char_indices().map(|(at, _)| at).chain([text.len()]).collect()
    }

    #[test]
    fn an_edit_that_reaches_past_its_block_reparses_what_it_reaches() {
        for (before, after) in [
            ("para\n# head\n\nnext\n", "para\nhead\n\nnext\n"),
            ("[a]: https://x.y\n\nuse [b] here\n", "[a]: https://x.y\n\nuse [a] here\n"),
            ("1. a\n\n7. b\n", "1. a\n\n7. bc\n"),
        ] {
            let mut model = Blocks::new(before.into());
            model.replace_source(after);
            assert_eq!(model.blocks(), parsed(after), "{before:?} became {after:?}");
        }
    }

    #[test]
    fn an_edited_file_has_the_blocks_a_full_parse_finds() {
        for document in reparse_documents() {
            let at = boundaries(&document);
            for (n, &start) in at.iter().enumerate().step_by(2) {
                let typed = TYPED[n / 2 % TYPED.len()];
                let end = at[(n + 1 + n % 5).min(at.len() - 1)];
                for after in [format!("{}{typed}{}", &document[..start], &document[start..]), format!("{}{}", &document[..start], &document[end..])] {
                    let mut model = Blocks::new(document.clone());
                    model.replace_source(&after);
                    assert_eq!(model.blocks(), parsed(&after), "{document:?} became {after:?}");
                }
            }
            let mut model = Blocks::new(document.clone());
            let mut text = document.clone();
            let mut seed = 7usize;
            for step in 0..80 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let at = boundaries(&text);
                let start = at[(seed >> 33) % at.len()];
                if step % 3 == 2 {
                    let end = at[((seed >> 33) % at.len() + 1 + step % 4).min(at.len() - 1)];
                    text.replace_range(start..end, "");
                } else {
                    text.insert_str(start, TYPED[(seed >> 40) % TYPED.len()]);
                }
                model.replace_source(&text);
                assert_eq!(model.blocks(), parsed(&text), "step {step} of {document:?}");
            }
            while model.undo(false) {
                assert_eq!(written(&model), parsed(model.to_markdown()));
            }
            assert_eq!(model.to_markdown(), document);
        }
    }

    #[test]
    fn block_edits_and_undo_leave_the_blocks_a_full_parse_finds() {
        for document in reparse_documents() {
            let mut model = Blocks::new(document.clone());
            let mut at = 1;
            let mut steps = 0;
            while at < model.blocks().len() {
                let block = model.blocks()[at].clone();
                let words: String = model.spans(at).iter().map(|span| span.text.as_str()).collect();
                let edit = match steps % 6 {
                    _ if !is_inline(&block.kind) => Edit::Insert { at, kind: Kind::Paragraph, depth: 0, spans: Vec::new() },
                    0 => Edit::Split { at, offset: words.char_indices().nth(words.chars().count() / 2).map_or(0, |(offset, _)| offset) },
                    1 => text(at, vec![plain(&format!("{words} typed"))]),
                    2 => retype(at, Kind::Bullet, 0),
                    3 if is_inline(&model.blocks()[at - 1].kind) => Edit::Merge { at },
                    4 => insert(at, Kind::Heading(2), 0, "new heading"),
                    _ => Edit::Remove { at },
                };
                model.apply(edit);
                assert_eq!(written(&model), parsed(model.to_markdown()), "edit {steps} in {document:?}");
                at += 2;
                steps += 1;
            }
            while model.undo(false) {
                assert_eq!(written(&model), parsed(model.to_markdown()));
            }
            assert_eq!(model.to_markdown(), document);
            while model.undo(true) {
                assert_eq!(written(&model), parsed(model.to_markdown()));
            }
        }
    }
}
