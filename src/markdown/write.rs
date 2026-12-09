use super::blocks::Span;
use super::parse::{Align, Block, Kind, Run, Style};

pub struct House {
    bullet: char,
    delimiter: char,
    italic: char,
    bold: char,
    fence: String,
    setext: bool,
    rule: String,
    indent: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Strike,
    Bold,
    Italic,
}

impl House {
    pub fn detect(text: &str, blocks: &[Block]) -> House {
        let after = |block: &Block| &text[line_start(text, block.source.start) + lead(text, block).len()..];
        let items = blocks.iter().filter(|block| matches!(block.kind, Kind::Bullet | Kind::Task(_)));
        let runs = || blocks.iter().flat_map(|block| &block.runs).filter(|run| !run.style.code);
        let before = |run: &Run, n: usize| text[..run.source.start].chars().rev().take(n).collect::<String>();
        House {
            bullet: most(items.filter_map(|block| after(block).chars().next()).filter(|c| "-*+".contains(*c)), '-'),
            delimiter: most(
                blocks
                    .iter()
                    .filter(|block| matches!(block.kind, Kind::Numbered(_)))
                    .filter_map(|block| after(block).trim_start_matches(|c: char| c.is_ascii_digit()).chars().next()),
                '.',
            ),
            italic: most(runs().filter(|run| run.style.italic && !run.style.bold).filter_map(|run| before(run, 1).pop()).filter(|c| "*_".contains(*c)), '*'),
            bold: most(
                runs().filter(|run| run.style.bold && !run.style.italic).map(|run| before(run, 2)).filter(|m| m == "**" || m == "__").filter_map(|mut m| m.pop()),
                '*',
            ),
            fence: most(
                blocks.iter().filter(|block| matches!(block.kind, Kind::Code { .. })).filter_map(|block| {
                    let line = after(block);
                    let c = line.chars().next().filter(|c| "`~".contains(*c))?;
                    let fence = &line[..line.len() - line.trim_start_matches(c).len()];
                    (fence.len() >= 3).then(|| fence.to_string())
                }),
                "```".to_string(),
            ),
            setext: blocks
                .iter()
                .filter(|block| matches!(block.kind, Kind::Heading(1 | 2)))
                .map(|block| if after(block).starts_with('#') { -1 } else { 1 })
                .sum::<i32>()
                > 0,
            rule: blocks.iter().find(|block| block.kind == Kind::Rule).map_or("---".to_string(), |block| after(block).lines().next().unwrap_or("---").trim_end().to_string()),
            indent: most(
                blocks.iter().enumerate().filter(|(_, block)| is_item(&block.kind) && block.depth > 0).filter_map(|(i, child)| {
                    let parent = blocks[..i].iter().rev().take_while(|b| b.depth + 1 >= child.depth).find(|b| is_item(&b.kind) && b.depth + 1 == child.depth)?;
                    let offset = lead(text, child).len().checked_sub(lead(text, parent).len())?;
                    Some((offset != marker_width(text, parent)).then_some(offset))
                }),
                None,
            ),
        }
    }

    pub fn container(&self, text: &str, before: &[&Block], depth: u8) -> String {
        let step = |levels: u8| " ".repeat(self.indent.unwrap_or(2) * usize::from(levels));
        if depth == 0 {
            return String::new();
        }
        let Some(block) = before.iter().rev().find(|b| b.depth <= depth && !is_indented_code(text, b)) else {
            return step(depth);
        };
        let lead = lead(text, block);
        if block.depth == depth {
            return enclosing(text, block);
        }
        let (base, level) = match block.kind {
            Kind::Bullet | Kind::Numbered(_) | Kind::Task(_) => (format!("{lead}{}", " ".repeat(self.child_width(marker_width(text, block)))), block.depth + 1),
            Kind::Quote => (lead.to_string(), block.depth + 1),
            _ => (lead.to_string(), block.depth),
        };
        base + &step(depth - level)
    }

    fn child_width(&self, marker: usize) -> usize {
        self.indent.map_or(marker, |indent| indent.max(marker).min(marker + 3))
    }

    pub fn marker(&self, kind: &Kind) -> String {
        match kind {
            Kind::Heading(level) => format!("{} ", "#".repeat(usize::from(*level))),
            Kind::Bullet => format!("{} ", self.bullet),
            Kind::Numbered(n) => format!("{n}{} ", self.delimiter),
            Kind::Task(done) => format!("{} [{}] ", self.bullet, if *done { 'x' } else { ' ' }),
            Kind::Quote => "> ".into(),
            Kind::Footnote { label } => format!("[^{label}]: "),
            _ => String::new(),
        }
    }

    pub fn setext(&self, kind: &Kind) -> bool {
        self.setext && matches!(kind, Kind::Heading(1 | 2))
    }

    pub fn block(&self, container: &str, kind: &Kind, spans: &[Span]) -> String {
        let plain: String = spans.iter().map(|span| span.text.as_str()).collect();
        let body = || self.inline(spans, false);
        let hanging = |marker: String, hang: usize| {
            let cont = format!("\n{container}{}", " ".repeat(hang));
            format!("{container}{marker}{}\n", body().replace('\n', &cont))
        };
        match kind {
            Kind::Paragraph => hanging(String::new(), 0),
            Kind::Heading(level) if self.setext(kind) => {
                let body = body();
                let underline = if *level == 1 { "=" } else { "-" }.repeat(body.chars().count().max(3));
                format!("{container}{body}\n{container}{underline}\n")
            }
            Kind::Heading(_) => format!("{container}{}{}\n", self.marker(kind), body()),
            Kind::Bullet | Kind::Numbered(_) | Kind::Task(_) | Kind::Quote | Kind::Footnote { .. } => {
                let hang = match kind {
                    Kind::Quote => return format!("{container}> {}\n", body().replace('\n', &format!("\n{container}> "))),
                    Kind::Task(_) => 2,
                    Kind::Footnote { .. } => 4,
                    _ => self.marker(kind).len(),
                };
                hanging(self.marker(kind), hang)
            }
            Kind::Code { language } => self.code(container, language, &plain),
            Kind::Raw => plain.split('\n').map(|line| format!("{container}{line}\n")).collect(),
            Kind::FrontMatter => format!("---\n{}---\n", lines("", &plain)),
            Kind::Rule => format!("{container}{}\n", self.rule),
            Kind::Image { src, alt } => format!("{container}![{}]({})\n", escape(alt, None, None, false, false), destination(src)),
            Kind::Table { align, rows } => self.table(container, align, rows),
        }
    }

    fn code(&self, container: &str, language: &str, code: &str) -> String {
        let tick = self.fence.chars().next().unwrap_or('`');
        let longest = code.lines().map(|line| line.trim_start().chars().take_while(|c| *c == tick).count()).max().unwrap_or(0);
        let fence = if longest >= self.fence.len() { tick.to_string().repeat(longest + 1) } else { self.fence.clone() };
        format!("{container}{fence}{language}\n{}{container}{fence}\n", lines(container, code))
    }

    fn table(&self, container: &str, align: &[Align], rows: &[Vec<Vec<Run>>]) -> String {
        let row = |cells: &Vec<Vec<Run>>| {
            let cells: Vec<String> = cells.iter().map(|cell| self.inline(&cell.iter().map(Span::from).collect::<Vec<_>>(), true)).collect();
            format!("{container}| {} |\n", cells.join(" | "))
        };
        let rule: Vec<&str> = align
            .iter()
            .map(|align| match align {
                Align::None => "---",
                Align::Left => ":--",
                Align::Center => ":-:",
                Align::Right => "--:",
            })
            .collect();
        let mut rows = rows.iter().map(row);
        let head = rows.next().unwrap_or_default();
        format!("{head}{container}| {} |\n{}", rule.join(" | "), rows.collect::<String>())
    }

    pub fn inline(&self, spans: &[Span], table: bool) -> String {
        let mut out = String::new();
        for group in spans.chunk_by(|a, b| a.link == b.link) {
            let line_start = out.is_empty();
            match &group[0].link {
                None => out.push_str(&self.styled(group, line_start, table)),
                Some(href) => out.push_str(&self.link(group, href, table)),
            }
        }
        out.trim_matches([' ', '\t']).to_string()
    }

    fn link(&self, group: &[Span], href: &str, table: bool) -> String {
        if let [span] = group
            && span.style == Style::default()
        {
            let text = span.text.as_str();
            let web = href.starts_with("http://") || href.starts_with("https://");
            if (web && href == text) || href.strip_prefix("mailto:") == Some(text) {
                return format!("<{text}>");
            }
            if text.get(..4).is_some_and(|head| head.eq_ignore_ascii_case("www.")) && href.strip_prefix("http://") == Some(text) {
                return text.to_string();
            }
        }
        format!("[{}]({})", self.styled(group, false, table), destination(href))
    }

    fn styled(&self, spans: &[Span], line_start: bool, table: bool) -> String {
        let mut out = String::new();
        let mut open: Vec<(Mark, String)> = Vec::new();
        let mut pending = String::new();
        for (i, span) in spans.iter().enumerate() {
            let core = span.text.trim_matches([' ', '\t']);
            if core.is_empty() {
                pending.push_str(&span.text);
                continue;
            }
            let lead = &span.text[..span.text.len() - span.text.trim_start_matches([' ', '\t']).len()];
            let trail = &span.text[lead.len() + core.len()..];
            let want: Vec<Mark> = [(span.style.strike, Mark::Strike), (span.style.bold, Mark::Bold), (span.style.italic, Mark::Italic)]
                .into_iter()
                .filter_map(|(on, mark)| on.then_some(mark))
                .collect();
            let keep = open.iter().take_while(|(mark, _)| want.contains(mark)).count();
            for (_, marker) in open.drain(keep..).rev() {
                out.push_str(&marker);
            }
            out.push_str(&pending);
            pending.clear();
            out.push_str(lead);
            for mark in want {
                if !open.iter().any(|(open, _)| *open == mark) {
                    let marker = self.emphasis(mark, out.chars().next_back());
                    out.push_str(&marker);
                    open.push((mark, marker));
                }
            }
            if span.style.code {
                out.push_str(&code_span(core));
            } else {
                let after = trail.chars().next().or_else(|| spans.get(i + 1).and_then(|next| next.text.chars().next()));
                let at_start = line_start && out.trim_start_matches([' ', '\t']).is_empty();
                let escaped = escape(core, out.chars().next_back(), after, at_start, table);
                out.push_str(&escaped);
            }
            pending.push_str(trail);
        }
        for (_, marker) in open.into_iter().rev() {
            out.push_str(&marker);
        }
        out + &pending
    }

    fn emphasis(&self, mark: Mark, before: Option<char>) -> String {
        let underscore_ok = !before.is_some_and(char::is_alphanumeric);
        let pick = |preferred: char| if preferred == '_' && underscore_ok { '_' } else { '*' };
        match mark {
            Mark::Strike => "~~".into(),
            Mark::Bold => pick(self.bold).to_string().repeat(2),
            Mark::Italic => pick(self.italic).to_string(),
        }
    }
}

fn most<T: PartialEq>(items: impl IntoIterator<Item = T>, default: T) -> T {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(seen, _)| *seen == item) {
            Some((_, n)) => *n += 1,
            None => counts.push((item, 1)),
        }
    }
    let best = counts.iter().map(|(_, n)| *n).max();
    counts.into_iter().find(|(_, n)| Some(*n) == best).map_or(default, |(item, _)| item)
}

pub fn is_item(kind: &Kind) -> bool {
    matches!(kind, Kind::Bullet | Kind::Numbered(_) | Kind::Task(_))
}

pub fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

pub fn lead<'a>(text: &'a str, block: &Block) -> &'a str {
    let line = &text[line_start(text, block.source.start)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t', '>']).len()]
}

pub fn enclosing(text: &str, block: &Block) -> String {
    let lead = lead(text, block);
    match block.kind {
        Kind::Quote => lead[..lead.rfind('>').unwrap_or(0)].to_string(),
        _ => lead.to_string(),
    }
}

pub fn blanked(prefix: &str) -> String {
    prefix.chars().map(|c| if c == '>' || c.is_whitespace() { c } else { ' ' }).collect()
}

fn marker_width(text: &str, block: &Block) -> usize {
    let rest = &text[line_start(text, block.source.start) + lead(text, block).len()..];
    let marker = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len() + 1;
    let spaces = rest[marker.min(rest.len())..].len() - rest[marker.min(rest.len())..].trim_start_matches(' ').len();
    marker + if (1..=4).contains(&spaces) { spaces } else { 1 }
}

fn is_indented_code(text: &str, block: &Block) -> bool {
    let rest = &text[line_start(text, block.source.start) + lead(text, block).len()..];
    matches!(block.kind, Kind::Code { .. }) && !rest.starts_with("```") && !rest.starts_with("~~~")
}

fn lines(prefix: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    text.split('\n').map(|line| format!("{prefix}{line}\n")).collect()
}

fn destination(href: &str) -> String {
    if href.is_empty() || href.contains([' ', '(', ')', '<', '>']) { format!("<{}>", href.replace('<', "\\<").replace('>', "\\>")) } else { href.to_string() }
}

fn code_span(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = text.starts_with('`') || text.ends_with('`') || (text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty());
    let pad = if pad { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

pub fn entity_len(text: &str) -> Option<usize> {
    let name = text.strip_prefix('&')?;
    let len = name.len() - name.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '#').len();
    (len > 0 && name[len..].starts_with(';')).then_some(len + 2)
}

pub fn escape(text: &str, before: Option<char>, after: Option<char>, line_start: bool, table: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at_line_start = line_start;
    let mut delimiter = None;
    for (i, &c) in chars.iter().enumerate() {
        let prev = if i == 0 { before } else { Some(chars[i - 1]) };
        let next = chars.get(i + 1).copied().or(after);
        if c == '\n' {
            out.push_str("\\\n");
            at_line_start = true;
            continue;
        }
        let mut needs = match c {
            '\\' | '`' | '*' | '[' | ']' | '~' => true,
            '_' => !(prev.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric)),
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || "/!?".contains(n)),
            '&' => entity_len(&text[text.char_indices().nth(i).map_or(0, |(at, _)| at)..]).is_some(),
            '|' => table,
            _ => delimiter == Some(i),
        };
        if at_line_start && c != ' ' && c != '\t' {
            at_line_start = false;
            needs |= "#>+-=".contains(c);
            if c.is_ascii_digit() {
                let digits = chars[i..].iter().take_while(|d| d.is_ascii_digit()).count();
                delimiter = chars.get(i + digits).filter(|d| matches!(d, '.' | ')')).map(|_| i + digits);
            }
        }
        if needs {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
