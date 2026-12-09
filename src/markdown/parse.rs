use std::collections::HashSet;
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub depth: u8,
    pub source: Range<usize>,
    pub runs: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Heading(u8),
    Paragraph,
    Bullet,
    Numbered(u64),
    Task(bool),
    Quote,
    Code { language: String },
    Table { align: Vec<Align>, rows: Vec<Vec<Vec<Run>>> },
    Image { src: String, alt: String },
    Rule,
    Footnote { label: String },
    FrontMatter,
    Raw,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub source: Range<usize>,
    pub style: Style,
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

pub fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut builder = Builder { text, ..Builder::default() };
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        builder.event(event, range);
    }
    builder.blocks
}

pub fn slug(heading: &str, taken: &mut HashSet<String>) -> String {
    let base: String = heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect();
    let mut slug = base.clone();
    for n in 1.. {
        if !taken.contains(&slug) {
            break;
        }
        slug = format!("{base}-{n}");
    }
    taken.insert(slug.clone());
    slug
}

enum Container {
    Quote,
    List(Option<u64>),
    Item { kind: Kind, used: bool },
}

struct Open {
    kind: Kind,
    start: usize,
    end: usize,
    runs: Vec<Run>,
    in_tight_item: bool,
    owns_item: bool,
    images: Vec<(String, String)>,
    has_text: bool,
}

struct Table {
    align: Vec<Align>,
    rows: Vec<Vec<Vec<Run>>>,
    start: usize,
}

#[derive(Default)]
struct Builder<'a> {
    text: &'a str,
    blocks: Vec<Block>,
    containers: Vec<Container>,
    marker_start: Option<usize>,
    open: Option<Open>,
    table: Option<Table>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
    image: Option<(String, String)>,
}

impl Builder<'_> {
    fn event(&mut self, event: Event, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range),
            Event::Text(text) | Event::Html(text) => self.inline(text.into_string(), range, false),
            Event::Code(text) => self.inline(text.into_string(), range, true),
            Event::InlineHtml(_) | Event::FootnoteReference(_) => self.inline(self.text[range.clone()].to_string(), range, false),
            Event::SoftBreak => self.inline(" ".into(), range, false),
            Event::HardBreak => self.inline("\n".into(), range, false),
            Event::TaskListMarker(checked) => self.task(checked),
            Event::Rule => {
                self.enter_block(range.start);
                let start = self.marker_start.take().unwrap_or(range.start);
                self.emit(Kind::Rule, start..range.end, Vec::new());
            }
            Event::InlineMath(_) | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.close_tight_item();
                let (kind, owns_item) = self.paragraph_kind();
                self.open(kind, range.start, owns_item);
            }
            Tag::Heading { level, .. } => self.open_block(Kind::Heading(level as u8), range.start),
            Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                let language = info.split_whitespace().next().unwrap_or_default().to_string();
                self.open_block(Kind::Code { language }, range.start);
            }
            Tag::CodeBlock(CodeBlockKind::Indented) => self.open_block(Kind::Code { language: String::new() }, range.start),
            Tag::HtmlBlock => self.open_block(Kind::Raw, range.start),
            Tag::MetadataBlock(_) => self.open_block(Kind::FrontMatter, range.start),
            Tag::BlockQuote(_) => {
                self.enter_block(range.start);
                self.marker_start.get_or_insert(range.start);
                self.containers.push(Container::Quote);
            }
            Tag::List(first) => {
                self.enter_block(range.start);
                self.containers.push(Container::List(first));
            }
            Tag::Item => {
                let kind = match self.containers.last_mut() {
                    Some(Container::List(Some(number))) => {
                        *number += 1;
                        Kind::Numbered(*number - 1)
                    }
                    _ => Kind::Bullet,
                };
                self.marker_start.get_or_insert(range.start);
                self.containers.push(Container::Item { kind, used: false });
            }
            Tag::FootnoteDefinition(label) => {
                self.enter_block(range.start);
                self.marker_start.get_or_insert(range.start);
                self.containers.push(Container::Item { kind: Kind::Footnote { label: label.into_string() }, used: false });
            }
            Tag::Table(align) => {
                self.enter_block(range.start);
                let align = align.into_iter().map(Align::from).collect();
                let start = self.marker_start.take().unwrap_or(range.start);
                self.table = Some(Table { align, rows: Vec::new(), start });
            }
            Tag::TableHead | Tag::TableRow => self.table.iter_mut().for_each(|table| table.rows.push(Vec::new())),
            Tag::TableCell => self.table.iter_mut().filter_map(|table| table.rows.last_mut()).for_each(|row| row.push(Vec::new())),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { link_type, dest_url, .. } => {
                self.links.push(if link_type == LinkType::Email { format!("mailto:{dest_url}") } else { dest_url.into_string() })
            }
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.into_string(), String::new())),
            Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition | Tag::Superscript | Tag::Subscript => {}
        }
    }

    fn end(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::MetadataBlock(_) => self.close(range.end),
            TagEnd::BlockQuote(_) | TagEnd::List(_) => {
                self.marker_start = None;
                self.containers.pop();
            }
            TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.close_tight_item();
                if let Some(Container::Item { kind, used: false }) = self.containers.pop() {
                    let start = self.marker_start.take().unwrap_or(range.start);
                    self.emit(kind, start..range.end, Vec::new());
                }
            }
            TagEnd::Table => {
                if let Some(Table { align, mut rows, start }) = self.table.take() {
                    for cell in rows.iter_mut().flatten() {
                        *cell = finish(self.text, std::mem::take(cell));
                    }
                    self.emit(Kind::Table { align, rows }, start..range.end, Vec::new());
                }
            }
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                if let (Some(image), Some(open)) = (self.image.take(), self.open.as_mut()) {
                    open.images.push(image);
                }
            }
            TagEnd::TableHead
            | TagEnd::TableRow
            | TagEnd::TableCell
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
    }

    fn inline(&mut self, text: String, range: Range<usize>, code: bool) {
        let style = Style { bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, code };
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(&text);
        }
        let has_text = self.image.is_none() && !text.trim().is_empty();
        let run = Run { text, source: range, style, link: self.links.last().cloned() };
        if let Some(table) = &mut self.table {
            if let Some(cell) = table.rows.last_mut().and_then(|row| row.last_mut()) {
                cell.push(run);
            }
            return;
        }
        if self.open.is_none() {
            let (kind, owns_item) = self.paragraph_kind();
            self.open(kind, run.source.start, owns_item);
            self.open.as_mut().expect("just opened").in_tight_item = true;
        }
        let open = self.open.as_mut().expect("opened above");
        open.end = open.end.max(run.source.end);
        open.has_text |= has_text;
        open.runs.push(run);
    }

    fn task(&mut self, checked: bool) {
        if let Some(Container::Item { kind, .. }) = self.containers.last_mut() {
            *kind = Kind::Task(checked);
        }
        if let Some(open) = self.open.as_mut().filter(|open| open.owns_item) {
            open.kind = Kind::Task(checked);
        }
    }

    fn paragraph_kind(&mut self) -> (Kind, bool) {
        match self.containers.last_mut() {
            Some(Container::Item { kind, used: used @ false }) => {
                *used = true;
                (kind.clone(), true)
            }
            Some(Container::Quote) => (Kind::Quote, false),
            _ => (Kind::Paragraph, false),
        }
    }

    fn open_block(&mut self, kind: Kind, start: usize) {
        self.enter_block(start);
        self.open(kind, start, false);
    }

    fn enter_block(&mut self, at: usize) {
        self.close_tight_item();
        if let Some(Container::Item { kind, used: used @ false }) = self.containers.last_mut() {
            *used = true;
            let kind = kind.clone();
            let start = self.marker_start.take().unwrap_or(at);
            self.emit(kind, start..at, Vec::new());
        }
    }

    fn open(&mut self, kind: Kind, start: usize, owns_item: bool) {
        let start = self.marker_start.take().map_or(start, |marker| marker.min(start));
        self.open = Some(Open { kind, start, end: start, runs: Vec::new(), in_tight_item: false, owns_item, images: Vec::new(), has_text: false });
    }

    fn close_tight_item(&mut self) {
        if let Some(open) = self.open.as_ref().filter(|open| open.in_tight_item) {
            let line_end = self.text[open.end..].find('\n').map_or(self.text.len(), |newline| open.end + newline + 1);
            self.close(line_end);
        }
    }

    fn close(&mut self, end: usize) {
        let Some(open) = self.open.take() else { return };
        let runs = finish(self.text, open.runs);
        match (open.kind, open.images.as_slice()) {
            (Kind::Paragraph, [(src, alt)]) if !open.has_text => {
                self.emit(Kind::Image { src: src.clone(), alt: alt.clone() }, open.start..end, Vec::new())
            }
            (kind, _) => self.emit(kind, open.start..end, runs),
        }
    }

    fn emit(&mut self, kind: Kind, source: Range<usize>, runs: Vec<Run>) {
        let own_container = matches!(kind, Kind::Quote | Kind::Bullet | Kind::Numbered(_) | Kind::Task(_));
        let nesting = self.containers.iter().filter(|c| matches!(c, Container::Quote | Container::List(_))).count();
        let depth = u8::try_from(nesting.saturating_sub(usize::from(own_container))).unwrap_or(u8::MAX);
        let source = from_line_start(self.text, source.start)..through_line_end(self.text, source.end);
        self.blocks.push(Block { kind, depth, source, runs });
    }
}

impl From<pulldown_cmark::Alignment> for Align {
    fn from(align: pulldown_cmark::Alignment) -> Self {
        match align {
            pulldown_cmark::Alignment::None => Align::None,
            pulldown_cmark::Alignment::Left => Align::Left,
            pulldown_cmark::Alignment::Center => Align::Center,
            pulldown_cmark::Alignment::Right => Align::Right,
        }
    }
}

fn from_line_start(text: &str, start: usize) -> usize {
    let line_start = text[..start].rfind('\n').map_or(0, |newline| newline + 1);
    if text[line_start..start].trim().is_empty() { line_start } else { start }
}

fn through_line_end(text: &str, end: usize) -> usize {
    if text[..end].ends_with('\n') {
        return end;
    }
    let rest = &text[end..];
    match rest.find('\n') {
        Some(newline) if rest[..newline].trim().is_empty() => end + newline + 1,
        None if rest.trim().is_empty() => text.len(),
        _ => end,
    }
}

fn finish(source: &str, pieces: Vec<Run>) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut group: Vec<Run> = Vec::new();
    for piece in pieces {
        if group.last().is_some_and(|last| last.style != piece.style || last.link != piece.link) {
            split_links(source, std::mem::take(&mut group), &mut runs);
        }
        group.push(piece);
    }
    split_links(source, group, &mut runs);
    runs
}

fn split_links(source: &str, group: Vec<Run>, runs: &mut Vec<Run>) {
    let Some(first) = group.first() else { return };
    let (style, link) = (first.style, first.link.clone());
    let text: String = group.iter().map(|piece| piece.text.as_str()).collect();
    let source_at = |offset: usize, is_end: bool| {
        let mut piece_start = 0;
        for (i, piece) in group.iter().enumerate() {
            let piece_end = piece_start + piece.text.len();
            let inside = offset < piece_end || (offset == piece_end && (is_end || i + 1 == group.len()));
            if inside {
                return if source[piece.source.clone()] == piece.text {
                    piece.source.start + offset - piece_start
                } else if offset == piece_start {
                    piece.source.start
                } else {
                    piece.source.end
                };
            }
            piece_start = piece_end;
        }
        group[group.len() - 1].source.end
    };
    let found = if link.is_none() && !style.code { find_links(&text) } else { Vec::new() };
    let mut done = 0;
    let mut push = |range: Range<usize>, link: Option<String>| {
        if !range.is_empty() {
            runs.push(Run { text: text[range.clone()].to_string(), source: source_at(range.start, false)..source_at(range.end, true), style, link });
        }
    };
    for (url, href) in found {
        push(done..url.start, None);
        done = url.end;
        push(url, Some(href));
    }
    push(done..text.len(), link);
}

fn find_links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(ch) = text[at..].chars().next() {
        let after_boundary = text[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "*_~(".contains(c));
        if after_boundary && let Some(len) = link_len(&text[at..]) {
            let url = &text[at..at + len];
            let href = if url.len() >= 4 && url[..4].eq_ignore_ascii_case("www.") { format!("http://{url}") } else { url.to_string() };
            found.push((at..at + len, href));
            at += len;
        } else {
            at += ch.len_utf8();
        }
    }
    found
}

fn link_len(rest: &str) -> Option<usize> {
    let starts = |prefix: &str| rest.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix));
    let host_start = ["https://", "http://", "www."].into_iter().find(|prefix| starts(prefix)).map(|prefix| if prefix == "www." { 0 } else { prefix.len() })?;
    let mut len = rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len());
    loop {
        let url = &rest[..len];
        let unbalanced = url.ends_with(')') && url.matches(')').count() > url.matches('(').count();
        if !(unbalanced || url.ends_with(['?', '!', '.', ',', ':', '*', '_', '~'])) {
            break;
        }
        len -= 1;
    }
    let host = &rest[host_start..len];
    let host = &host[..host.find(|c: char| !(c.is_alphanumeric() || "-_.".contains(c))).unwrap_or(host.len())];
    let segments: Vec<&str> = host.split('.').collect();
    let valid = segments.len() >= 2 && segments.iter().all(|s| !s.is_empty()) && segments.iter().rev().take(2).all(|s| !s.contains('_'));
    valid.then_some(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(text: &str) -> Vec<(Kind, u8, &str)> {
        parse(text).into_iter().map(|block| (block.kind, block.depth, &text[block.source])).collect()
    }

    fn runs(text: &str) -> Vec<(String, &str, Style, Option<String>)> {
        parse(text).into_iter().flat_map(|block| block.runs).map(|run| (run.text, &text[run.source], run.style, run.link)).collect()
    }

    fn plain(text: &str) -> (String, &str, Style, Option<String>) {
        (text.into(), text, Style::default(), None)
    }

    fn linked<'a>(text: &'a str, href: &str) -> (String, &'a str, Style, Option<String>) {
        (text.into(), text, Style::default(), Some(href.into()))
    }

    const DOCUMENT: &str = "---\ntitle: x\n---\n# Head\n\nPara one\nline two\n\n- a\n- [x] b\n  - c\n-\n\n3. loose\n\n   second\n4. two\n\n> quote\n> > deeper\n\n```rust title\nfn x() {}\n```\n\n    indented\n\n| a | b |\n|:-|-:|\n| 1 | 2 |\n\n<div>\nhi\n</div>\n\n![alt *x*](p.png)\n\n[^1]: foot\n\n***\n";

    #[test]
    fn blocks_carry_their_kind_depth_and_source() {
        assert_eq!(
            outline(DOCUMENT)
                .into_iter()
                .map(|(kind, depth, source)| (if let Kind::Table { .. } = kind { Kind::Raw } else { kind }, depth, source))
                .collect::<Vec<_>>(),
            vec![
                (Kind::FrontMatter, 0, "---\ntitle: x\n---\n"),
                (Kind::Heading(1), 0, "# Head\n"),
                (Kind::Paragraph, 0, "Para one\nline two\n"),
                (Kind::Bullet, 0, "- a\n"),
                (Kind::Task(true), 0, "- [x] b\n"),
                (Kind::Bullet, 1, "  - c\n"),
                (Kind::Bullet, 0, "-\n"),
                (Kind::Numbered(3), 0, "3. loose\n"),
                (Kind::Paragraph, 1, "   second\n"),
                (Kind::Numbered(4), 0, "4. two\n"),
                (Kind::Quote, 0, "> quote\n"),
                (Kind::Quote, 1, "> deeper\n"),
                (Kind::Code { language: "rust".into() }, 0, "```rust title\nfn x() {}\n```\n"),
                (Kind::Code { language: String::new() }, 0, "    indented\n"),
                (Kind::Raw, 0, "| a | b |\n|:-|-:|\n| 1 | 2 |\n"),
                (Kind::Raw, 0, "<div>\nhi\n</div>\n"),
                (Kind::Image { src: "p.png".into(), alt: "alt x".into() }, 0, "![alt *x*](p.png)\n"),
                (Kind::Footnote { label: "1".into() }, 0, "[^1]: foot\n"),
                (Kind::Rule, 0, "***\n"),
            ]
        );
    }

    #[test]
    fn text_between_blocks_is_only_blank_lines_indents_and_quote_markers() {
        for text in [DOCUMENT, "> a\n>\n> b\n", "- a\n\n  b\n\n  - c\n", ">\n\npara", "1. x\n   ```\n   code\n   ```\n", "- *a*\n  - [b](c)\n- `d`"] {
            let mut at = 0;
            for block in parse(text) {
                assert!(block.source.start >= at, "{text:?}: {block:?} overlaps the block before it");
                let gap = &text[at..block.source.start];
                assert!(gap.chars().all(|c| c.is_whitespace() || c == '>'), "{text:?}: gap {gap:?}");
                for run in &block.runs {
                    assert!(block.source.start <= run.source.start && run.source.end <= block.source.end, "{text:?}: {run:?} outside {block:?}");
                }
                at = block.source.end;
            }
            assert!(text[at..].chars().all(|c| c.is_whitespace() || c == '>'), "{text:?}: tail {:?}", &text[at..]);
        }
    }

    #[test]
    fn inline_runs_carry_style_link_and_source() {
        let bold = Style { bold: true, ..Style::default() };
        let both = Style { bold: true, italic: true, ..Style::default() };
        let code = Style { code: true, ..Style::default() };
        let strike = Style { strike: true, ..Style::default() };
        assert_eq!(
            runs("Some **bold _both_** `co de` ~~gone~~ [a *b*](https://x.y) <me@x.y> 1 \\* 2\nnext  \nline"),
            vec![
                plain("Some "),
                ("bold ".into(), "bold ", bold, None),
                ("both".into(), "both", both, None),
                plain(" "),
                ("co de".into(), "`co de`", code, None),
                plain(" "),
                ("gone".into(), "gone", strike, None),
                plain(" "),
                linked("a ", "https://x.y"),
                ("b".into(), "b", Style { italic: true, ..Style::default() }, Some("https://x.y".into())),
                plain(" "),
                linked("me@x.y", "mailto:me@x.y"),
                (" 1 * 2 next\nline".into(), " 1 \\* 2\nnext  \nline", Style::default(), None),
            ]
        );
    }

    #[test]
    fn tables_keep_alignment_and_cell_runs() {
        let [block] = parse("| a | **b** |\n|:-:|--|\n| www.x.com | |\n").try_into().unwrap();
        let Kind::Table { align, rows } = block.kind else { panic!("{block:?}") };
        assert_eq!(align, [Align::Center, Align::None]);
        let run = |text: &str, source: Range<usize>, style, link: Option<&str>| Run { text: text.into(), source, style, link: link.map(String::from) };
        assert_eq!(
            rows,
            vec![
                vec![vec![run("a", 2..3, Style::default(), None)], vec![run("b", 8..9, Style { bold: true, ..Style::default() }, None)]],
                vec![vec![run("www.x.com", 25..34, Style::default(), Some("http://www.x.com"))], vec![]],
            ]
        );
    }

    #[test]
    fn bare_www_and_http_addresses_become_links() {
        assert_eq!(
            runs("See www.commonmark.org/help, (https://x.org/a_(b)) and WWW.Shout.com?! &amp; www.x.com/a."),
            vec![
                plain("See "),
                linked("www.commonmark.org/help", "http://www.commonmark.org/help"),
                plain(", ("),
                linked("https://x.org/a_(b)", "https://x.org/a_(b)"),
                plain(") and "),
                linked("WWW.Shout.com", "http://WWW.Shout.com"),
                ("?! & ".into(), "?! &amp; ", Style::default(), None),
                linked("www.x.com/a", "http://www.x.com/a"),
                plain("."),
            ]
        );
    }

    #[test]
    fn text_that_only_looks_like_an_address_stays_plain() {
        for text in ["awww.x.com", "www.", "www.x_y.z_z", "http://localhost", "`www.x.com`", "[www.x.com](https://other.org)"] {
            let links: Vec<Option<String>> = parse(text).into_iter().flat_map(|block| block.runs).map(|run| run.link).collect();
            assert!(links.iter().all(|link| link.as_deref().is_none_or(|href| href == "https://other.org")), "{text:?}: {links:?}");
        }
    }

    #[test]
    fn slugs_follow_github() {
        let mut taken = HashSet::new();
        let slugs: Vec<String> = ["Hello, World!", "Hello World", "Hello World", "Tiêu đề", "🎉 Party_time", "a-1", "a", "a"].into_iter().map(|h| slug(h, &mut taken)).collect();
        assert_eq!(slugs, ["hello-world", "hello-world-1", "hello-world-2", "tiêu-đề", "-party_time", "a-1", "a", "a-2"]);
    }
}
