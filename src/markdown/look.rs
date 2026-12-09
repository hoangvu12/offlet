use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use zgx::scene::Color;
use zgx::text_layout::LineHeight;
use zgx::widgets::{LineInset, LineMark, LineSpans, SpanStyle};

use super::editor::{Class, Note, PICTURE, class, plain_of};
use super::highlight;
use super::parse::{Align, Kind, Run};
use crate::theme::{self, DARK, Palette};

pub const ROW: f32 = 32.;
const CHAR: f32 = 7.4;
const ITEM: f32 = 28.;
const QUOTE: f32 = 20.;

pub enum Picture {
    Shown(NonZeroU32),
    Missing(String),
}

const MISSING: f32 = 56.;

pub struct Look {
    pub palette: Palette,
    pub scale: f32,
    pub width: f32,
    pub pictures: HashMap<String, Picture>,
}

impl Look {
    pub fn new(palette: Palette) -> Self {
        Look { palette, scale: 1., width: 700., pictures: HashMap::new() }
    }

    fn line(&self) -> f32 {
        LineHeight::NORMAL.resolve(self.size())
    }

    fn dark(&self) -> bool {
        self.palette == DARK
    }

    fn color(&self, value: u32) -> Color {
        theme::color(value)
    }

    pub fn size(&self) -> f32 {
        15. * self.scale
    }
}

fn heading(level: u8) -> (f32, f32, u16, f32) {
    match level {
        1 => (30., 40., 700, 22.),
        2 => (24., 32., 650, 18.),
        3 => (20., 28., 600, 12.),
        _ => (17., 24., 600, 10.),
    }
}

pub fn spans(note: &Note, index: usize, line: &str, look: &Look) -> LineSpans {
    let Some(info) = note.line(index) else { return Vec::new() };
    let shown = &note.blocks()[info.block];
    let end = info.start + line.len();
    let s = look.scale;
    let whole = 0..line.len();
    let mut out: LineSpans = Vec::new();
    let mut base = |style: SpanStyle| {
        if !line.is_empty() {
            out.push((whole.clone(), style));
        }
    };
    match &shown.kind {
        Kind::Heading(level) => {
            let (size, height, weight, _) = heading(*level);
            base(SpanStyle::default().size(size * s).line_height(height * s).weight(weight));
        }
        Kind::Task(true) => base(SpanStyle::default().strike().color(look.color(look.palette.muted))),
        Kind::Code { .. } => base(SpanStyle::default().mono().size(13.5 * s)),
        Kind::Raw | Kind::FrontMatter => base(SpanStyle::default().mono().size(13.5 * s).color(look.color(look.palette.muted))),
        Kind::Image { src, .. } => {
            if let (Some(picture), Some(at)) = (look.pictures.get(src), line.find(PICTURE)) {
                let style = match picture {
                    Picture::Shown(id) => SpanStyle::default().inline_svg(*id),
                    Picture::Missing(_) => SpanStyle::default().color(Color(0, 0, 0, 0)),
                };
                out.push((at..at + PICTURE.len(), style));
            }
            return out;
        }
        _ => {}
    }
    if let Kind::Code { .. } = shown.kind {
        for (range, token) in &shown.tokens {
            let (from, to) = (range.start.max(info.start), range.end.min(end));
            if from < to {
                out.push((from - info.start..to - info.start, SpanStyle::default().color(highlight::color(*token, look.dark()))));
            }
        }
        return clamp(out, line);
    }
    if class(&shown.kind) != Class::Inline {
        return out;
    }
    let code_ink = look.color(if look.dark() { 0xFF7B72 } else { 0xC7254E });
    let code_wash = look.color(look.palette.hover);
    let mut start = 0;
    for span in &shown.spans {
        let (from, to) = (start.max(info.start), (start + span.text.len()).min(end));
        start += span.text.len();
        if from >= to {
            continue;
        }
        let mut style = SpanStyle::default();
        let mut any = false;
        if span.style.bold {
            style = style.weight(700);
            any = true;
        }
        if span.style.italic {
            style = style.italic();
            any = true;
        }
        if span.style.strike {
            style = style.strike();
            any = true;
        }
        if span.style.code {
            style = style.mono().background(code_wash).chip([3. * s, 1. * s], 3. * s).color(code_ink);
            any = true;
        }
        if span.link.is_some() {
            style = style.color(look.color(look.palette.accent)).underline();
            any = true;
        }
        if any {
            out.push((from - info.start..to - info.start, style));
        }
    }
    clamp(out, line)
}

fn clamp(spans: LineSpans, line: &str) -> LineSpans {
    spans
        .into_iter()
        .filter_map(|(range, style)| {
            let (start, end) = (range.start.min(line.len()), range.end.min(line.len()));
            (start < end && line.is_char_boundary(start) && line.is_char_boundary(end)).then_some((start..end, style))
        })
        .collect()
}

fn left(kind: &Kind, depth: u8) -> f32 {
    let depth = f32::from(depth);
    match kind {
        Kind::Bullet | Kind::Numbered(_) | Kind::Task(_) => ITEM * (depth + 1.),
        Kind::Quote => QUOTE * (depth + 1.),
        Kind::Footnote { .. } => ITEM,
        Kind::Code { .. } | Kind::Raw | Kind::FrontMatter => ITEM * depth + 16.,
        _ => ITEM * depth,
    }
}

pub fn inset(note: &Note, index: usize, look: &Look) -> LineInset {
    let Some(info) = note.line(index) else { return LineInset::default() };
    let shown = &note.blocks()[info.block];
    let s = look.scale;
    let x = left(&shown.kind, shown.depth) * s;
    let (above, below) = match &shown.kind {
        Kind::Heading(level) => (heading(*level).3, 4.),
        Kind::Bullet | Kind::Numbered(_) | Kind::Task(_) => (2., 2.),
        Kind::Code { .. } | Kind::Raw | Kind::FrontMatter => (12., 12.),
        Kind::Rule => (8., 8.),
        Kind::Image { src, .. } if matches!(look.pictures.get(src), Some(Picture::Missing(_))) => (8., 8. + (MISSING - look.line() / s).max(0.)),
        Kind::Image { .. } => (8., 8.),
        Kind::Table { rows, .. } => {
            let height = ROW * rows.len() as f32 * s;
            return LineInset::new(x, 10. * s, (height - look.line()).max(0.) + 10. * s);
        }
        _ => (4., 4.),
    };
    let inset = LineInset::new(x, if info.first { above * s } else { 0. }, if info.last { below * s } else { 0. });
    match class(&shown.kind) {
        Class::Code => inset.in_group(info.block as u32 + 1).unwrapped(),
        _ => inset,
    }
}

fn label(text: &str, color: Color, size: f32, x: f32, y: f32, width: f32, height: f32) -> LineMark {
    let mut mark = LineMark::new(x, y, width, height, Color(0, 0, 0, 0));
    mark.label = Some((Arc::from(text), color, size));
    mark
}

pub fn marks(note: &Note, index: usize, look: &Look) -> Vec<LineMark> {
    let Some(info) = note.line(index) else { return Vec::new() };
    let shown = &note.blocks()[info.block];
    let s = look.scale;
    let p = look.palette;
    let muted = look.color(p.muted);
    let x = left(&shown.kind, shown.depth) * s;
    let line = look.line();
    let size = look.size();
    match &shown.kind {
        Kind::Bullet if info.first => {
            let glyph = ["•", "◦", "▪"][usize::from(shown.depth) % 3];
            vec![label(glyph, muted, size, x - 16. * s, 0., 12. * s, line)]
        }
        Kind::Numbered(_) if info.first => {
            let mut mark = label(&format!("{}.", shown.ordinal), muted, size, x - 25. * s, 0., 24. * s, line);
            mark.tabular = true;
            vec![mark]
        }
        Kind::Footnote { label: name } if info.first => vec![label(&format!("{name}."), muted, 12. * s, 0., 2. * s, x, line)],
        Kind::Task(done) if info.first => {
            let edge = 15. * s;
            let mut tick = LineMark::new(x - 23. * s, (line - edge) / 2., edge, edge, if *done { look.color(p.accent) } else { Color(0, 0, 0, 0) });
            tick.radius = 3. * s;
            tick.border_width = 1.5 * s;
            tick.border_color = if *done { look.color(p.accent) } else { muted };
            let mut marks = vec![tick];
            if *done {
                marks.push(label("✓", look.color(p.on_accent), 12. * s, x - 21. * s, (line - edge) / 2. - 1. * s, edge, edge));
            }
            marks
        }
        Kind::Quote => {
            let mut bar = LineMark::new(x - 16. * s, if info.first { -2. * s } else { 0. }, 3. * s, f32::INFINITY, look.color(p.hairline));
            bar.radius = 1.5 * s;
            vec![bar]
        }
        Kind::Rule => vec![LineMark::new(0., line / 2., f32::INFINITY, 1., look.color(p.hairline))],
        Kind::Code { .. } | Kind::Raw | Kind::FrontMatter => {
            let mut wash = LineMark::new(x - 16. * s, if info.first { -12. * s } else { 0. }, f32::INFINITY, f32::INFINITY, look.color(p.chrome));
            wash.pinned = true;
            let mut marks = vec![wash];
            let name = match &shown.kind {
                Kind::Code { language } => language.as_str(),
                Kind::FrontMatter => "Properties",
                _ => "",
            };
            if info.first && !name.is_empty() {
                let mut tag = label(name, muted, 11. * s, 12. * s, -10. * s, name.chars().count() as f32 * 6. * s, 14. * s);
                tag.from_right = true;
                tag.pinned = true;
                marks.push(tag);
            }
            marks
        }
        Kind::Table { align, rows } => table(rows, align, x, look),
        Kind::Image { src, alt } => match look.pictures.get(src) {
            Some(Picture::Missing(text)) => {
                let width = look.width.min(640. * s);
                let mut card = LineMark::new(x, 0., width, MISSING * s, look.color(p.header_cell));
                card.radius = 6. * s;
                let shown = if alt.is_empty() { text.clone() } else { format!("{alt} · {text}") };
                vec![card, label(&shown, muted, 13. * s, x + 14. * s, (MISSING - 18.) * s / 2., width - 28. * s, 18. * s)]
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub fn columns(rows: &[Vec<Vec<Run>>], room: f32, s: f32) -> Vec<f32> {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths: Vec<f32> = (0..count)
        .map(|c| rows.iter().filter_map(|row| row.get(c)).map(|cell| plain_of(cell).chars().count() as f32 * CHAR * s + 20. * s).fold(60. * s, f32::max))
        .collect();
    let total: f32 = widths.iter().sum();
    if total > room && total > 0. {
        widths.iter_mut().for_each(|w| *w *= room / total);
    }
    widths
}

fn fit(text: &str, width: f32, s: f32) -> String {
    let room = ((width - 16. * s) / (CHAR * s)).floor().max(1.) as usize;
    if text.chars().count() <= room { text.to_string() } else { text.chars().take(room.saturating_sub(1)).chain(['…']).collect() }
}

fn table(rows: &[Vec<Vec<Run>>], align: &[Align], x: f32, look: &Look) -> Vec<LineMark> {
    let s = look.scale;
    let p = look.palette;
    let widths = columns(rows, look.width - x, s);
    let mut marks = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let y = r as f32 * ROW * s;
        let mut cx = x;
        for (c, width) in widths.iter().enumerate() {
            let mut cell = LineMark::new(cx, y, width + 1., ROW * s + 1., if r == 0 { look.color(p.header_cell) } else { Color(0, 0, 0, 0) });
            cell.border_color = look.color(p.hairline);
            cell.border_width = 1.;
            marks.push(cell);
            let text = fit(&row.get(c).map(|cell| plain_of(cell)).unwrap_or_default(), *width, s);
            let used = text.chars().count() as f32 * CHAR * s;
            let offset = match align.get(c) {
                Some(Align::Right) => (width - 8. * s - used).max(8. * s),
                Some(Align::Center) => ((width - used) / 2.).max(8. * s),
                _ => 8. * s,
            };
            marks.push(label(&text, look.color(p.ink), 14. * s, cx + offset, y + (ROW * s - 19. * s) / 2., width - 16. * s, 19. * s));
            cx += width;
        }
    }
    marks
}
