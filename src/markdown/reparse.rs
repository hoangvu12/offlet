use std::ops::Range;

use super::parse::{self, Block, Kind};
use super::write::line_start;

#[derive(Clone, Copy, Debug)]
pub struct Edited {
    start: usize,
    old_end: usize,
    new_end: usize,
    structural: bool,
}

impl Edited {
    pub fn new(text: &str, range: Range<usize>, new: &str) -> Self {
        let line = line_start(text, range.start);
        let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at);
        let column = range.start - line;
        let after = format!("{}{new}{}", &text[line..range.start], &text[range.end..end]);
        let structural = structural(&text[line..end], column) || structural(&after, column);
        Edited { start: range.start, old_end: range.end, new_end: range.start + new.len(), structural }
    }

    pub fn then(self, next: Edited) -> Edited {
        let end = self.new_end.max(next.old_end);
        Edited {
            start: self.start.min(next.start),
            old_end: self.old_end + (end - self.new_end),
            new_end: end - next.old_end + next.new_end,
            structural: self.structural || next.structural,
        }
    }
}

pub fn has_definitions(text: &str) -> bool {
    text.contains("]:")
}

pub fn window(text: &str, mut old: Vec<Block>, edited: Edited, definitions: bool) -> Option<Vec<Block>> {
    if edited.structural {
        return None;
    }
    let delta = edited.new_end as isize - edited.old_end as isize;
    let before = old.partition_point(|block| block.source.start <= edited.start);
    let first = old[..before].iter().rposition(|block| fresh(text, block.source.start, block));
    let from = first.map_or(0, |at| old[at].source.start);
    let after = old.partition_point(|block| block.source.start < edited.old_end);
    let last = (after..old.len()).find(|&at| fresh(text, old[at].source.start.wrapping_add_signed(delta), &old[at]));
    let to = last.map_or(text.len(), |at| old[at].source.start.wrapping_add_signed(delta));
    let piece = &text[from..to];
    if definitions && piece.contains('[') {
        return None;
    }
    let mut fresh_blocks = parse::parse(piece);
    let open_at_end = |block: &Block| block.kind == Kind::Raw && block.source.end >= piece.len();
    if to < text.len() && fresh_blocks.iter().any(open_at_end) {
        return None;
    }
    let (first, last) = (first.unwrap_or(0), last.unwrap_or(old.len()));
    for block in &mut fresh_blocks {
        shift(block, from as isize);
    }
    for block in &mut old[last..] {
        shift(block, delta);
    }
    old.splice(first..last, fresh_blocks);
    Some(old)
}

fn fresh(text: &str, line: usize, block: &Block) -> bool {
    let blank_before = line == 0 || (text[..line].ends_with('\n') && text[line_start(text, line - 1)..line].trim().is_empty());
    block.depth == 0
        && matches!(block.kind, Kind::Paragraph | Kind::Heading(_) | Kind::Code { .. } | Kind::Table { .. } | Kind::Image { .. } | Kind::Rule)
        && blank_before
}

fn shift(block: &mut Block, by: isize) {
    let moved = |range: &mut Range<usize>| *range = range.start.wrapping_add_signed(by)..range.end.wrapping_add_signed(by);
    moved(&mut block.source);
    for run in &mut block.runs {
        moved(&mut run.source);
    }
    if let Kind::Table { rows, .. } = &mut block.kind {
        for run in rows.iter_mut().flatten().flatten() {
            moved(&mut run.source);
        }
    }
}

fn structural(lines: &str, column: usize) -> bool {
    lines.split('\n').enumerate().any(|(i, line)| {
        let marker = marker_end(line);
        let trimmed = line.trim();
        let content = line[marker..].trim_start();
        trimmed.starts_with("```")
            || trimmed.starts_with("~~~")
            || content.starts_with("```")
            || content.starts_with("~~~")
            || (!trimmed.is_empty() && trimmed.chars().all(|c| matches!(c, '=' | '-' | ' ' | '\t')))
            || (content.starts_with('[') && content.contains("]:"))
            || (marker > 0 && (i > 0 || column <= marker))
    })
}

fn marker_end(line: &str) -> usize {
    let mut end = 0;
    loop {
        let rest = &line[end..];
        let indent = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let rest = &rest[indent..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let width = if rest.starts_with(['>', '-', '*', '+']) {
            1
        } else if digits > 0 && rest[digits..].starts_with(['.', ')']) {
            digits + 1
        } else if end > 0 && (rest.starts_with("[ ]") || rest.starts_with("[x]") || rest.starts_with("[X]")) {
            3
        } else {
            0
        };
        let separated = rest[width..].is_empty() || rest[width..].starts_with([' ', '\t']) || rest.starts_with('>');
        if width == 0 || !separated {
            return end;
        }
        end += indent + width;
    }
}
