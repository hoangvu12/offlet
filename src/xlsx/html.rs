use std::collections::{HashMap, HashSet};

use betteroffice_xlsx::{CellRange, CellRef, CellValue};
use xlsx_model::{BorderEdge, BorderStyle, CellFormat, Color, Fill, HAlign, NumberFormat, RunUnderline, VAlign};

pub struct PastedCell {
    pub value: CellValue,
    pub format: CellFormat,
}

pub struct Pasted {
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<PastedCell>,
    pub merges: Vec<CellRange>,
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("<br>"),
            _ => out.push(c),
        }
    }
    out
}

pub fn clipboard_html() -> Option<String> {
    let format = clipboard_win::raw::register_format("HTML Format")?;
    let _open = clipboard_win::Clipboard::new_attempts(10).ok()?;
    let mut bytes = Vec::new();
    clipboard_win::raw::get_vec(format.get(), &mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let start = text.find('<')?;
    Some(text[start..].trim_end_matches('\0').to_string())
}

pub fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest[..rest.len().min(12)].find(';').and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, end))
        });
        match entity {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn css_unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 && chars.peek().is_some_and(char::is_ascii_hexdigit) {
            hex.extend(chars.next());
        }
        if hex.is_empty() {
            out.extend(chars.next());
        } else {
            out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            if chars.peek() == Some(&' ') {
                chars.next();
            }
        }
    }
    out
}

pub fn declarations(css: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (i, c) in css.char_indices() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            (';', None) => {
                parts.push(&css[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&css[start..]);
    parts
        .into_iter()
        .filter_map(|part| part.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect()
}

fn strip(text: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(open) {
        out.push_str(&rest[..at]);
        let after = &rest[at + open.len()..];
        rest = after.find(close).map_or("", |end| &after[end + close.len()..]);
    }
    out.push_str(rest);
    out
}

fn style_rules(html: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut rules: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(open) = lower[from..].find("<style").map(|i| i + from) {
        let Some(body) = lower[open..].find('>').map(|i| open + i + 1) else { break };
        let end = lower[body..].find("</style").map_or(html.len(), |i| body + i);
        let sheet = strip(&html[body..end], "/*", "*/").replace("<!--", "").replace("-->", "");
        for rule in sheet.split('}') {
            let Some((selectors, body)) = rule.split_once('{') else { continue };
            let decls = declarations(body);
            for selector in selectors.split(',') {
                rules.entry(selector.trim().to_ascii_lowercase()).or_default().extend(decls.iter().cloned());
            }
        }
        from = end;
    }
    rules
}

pub fn attr(attrs: &str, wanted: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = attrs[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let (begin, end) = if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                let begin = i + 1;
                let end = attrs[begin..].find(quote as char).map_or(attrs.len(), |e| begin + e);
                i = end + 1;
                (begin, end)
            } else {
                let begin = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                (begin, i)
            };
            value = decode(&attrs[begin..end]);
        }
        if name == wanted {
            return Some(value);
        }
        if i == start {
            i += 1;
        }
    }
    None
}

pub struct Tag<'a> {
    pub name: String,
    pub closing: bool,
    pub attrs: &'a str,
}

pub fn tags(html: &str) -> impl Iterator<Item = (usize, Tag<'_>, usize)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let open = html[at..].find('<')? + at;
            if html[open..].starts_with("<!--") {
                at = html[open..].find("-->").map_or(html.len(), |end| open + end + 3);
                continue;
            }
            let close = html[open..].find('>')? + open;
            at = close + 1;
            let inner = &html[open + 1..close];
            let (closing, inner) = match inner.strip_prefix('/') {
                Some(rest) => (true, rest),
                None => (false, inner),
            };
            let name_end = inner.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(inner.len());
            let tag = Tag { name: inner[..name_end].to_ascii_lowercase(), closing, attrs: &inner[name_end..] };
            return Some((open, tag, close + 1));
        }
    })
}

fn parse_color(value: &str) -> Option<Color> {
    let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    let hex = match value.as_str() {
        "black" | "windowtext" => "000000".to_string(),
        "white" => "ffffff".into(),
        "red" => "ff0000".into(),
        "green" => "008000".into(),
        "lime" => "00ff00".into(),
        "blue" => "0000ff".into(),
        "yellow" => "ffff00".into(),
        "gray" | "grey" => "808080".into(),
        "silver" => "c0c0c0".into(),
        "maroon" => "800000".into(),
        "navy" => "000080".into(),
        "orange" => "ffa500".into(),
        "purple" => "800080".into(),
        "teal" => "008080".into(),
        "aqua" | "cyan" => "00ffff".into(),
        "fuchsia" | "magenta" => "ff00ff".into(),
        v if v.starts_with("rgb") => {
            let inside = v.split_once('(')?.1.trim_end_matches(')');
            let parts: Vec<u8> = inside.split(',').take(3).filter_map(|p| p.trim().parse::<f32>().ok()).map(|p| p.clamp(0., 255.) as u8).collect();
            let [r, g, b] = parts[..] else { return None };
            format!("{r:02x}{g:02x}{b:02x}")
        }
        v => {
            let digits = v.strip_prefix('#').filter(|d| d.chars().all(|c| c.is_ascii_hexdigit()))?;
            match digits.len() {
                6 => digits.to_string(),
                3 => digits.chars().flat_map(|c| [c, c]).collect(),
                _ => return None,
            }
        }
    };
    Some(Color::Rgb(format!("#{hex}")))
}

fn points(value: &str) -> Option<f64> {
    let value = value.trim();
    if let Some(n) = value.strip_suffix("pt") {
        return n.trim().parse().ok();
    }
    if let Some(n) = value.strip_suffix("px") {
        return n.trim().parse::<f64>().ok().map(|px| px * 0.75);
    }
    value.parse().ok()
}

fn border_edge(value: &str) -> Option<BorderEdge> {
    let lower = value.to_ascii_lowercase();
    if lower.contains("none") || lower.contains("hidden") {
        return None;
    }
    let width = lower.split_whitespace().find_map(points).unwrap_or(0.75);
    if width <= 0. {
        return None;
    }
    let style = if lower.contains("double") {
        BorderStyle::Double
    } else if lower.contains("dotted") {
        BorderStyle::Dotted
    } else if lower.contains("dashed") {
        BorderStyle::Dashed
    } else if width >= 1.5 {
        BorderStyle::Thick
    } else if width >= 1. {
        BorderStyle::Medium
    } else {
        BorderStyle::Thin
    };
    let color = lower.split_whitespace().find_map(parse_color);
    Some(BorderEdge { style, color })
}

fn number_format(value: &str) -> NumberFormat {
    let pattern = css_unescape(value.trim().trim_matches(|c| c == '"' || c == '\''));
    match pattern.as_str() {
        "General" | "general" => NumberFormat::Builtin { id: 0 },
        "@" => NumberFormat::Builtin { id: 49 },
        "Short Date" => NumberFormat::Builtin { id: 14 },
        "Percent" => NumberFormat::Builtin { id: 10 },
        "Fixed" => NumberFormat::Builtin { id: 2 },
        "Standard" => NumberFormat::Builtin { id: 4 },
        "Scientific" => NumberFormat::Builtin { id: 11 },
        _ => NumberFormat::Custom { pattern },
    }
}

fn apply(format: &mut CellFormat, name: &str, value: &str) {
    let lower = value.to_ascii_lowercase();
    match name {
        "font-weight" => format.font.bold = lower == "bold" || lower == "bolder" || lower.parse::<u32>().is_ok_and(|w| w >= 600),
        "font-style" => format.font.italic = lower.contains("italic") || lower.contains("oblique"),
        "text-decoration" | "text-decoration-line" => {
            format.font.underline = if lower.contains("underline") { RunUnderline::Single } else { RunUnderline::None };
            format.font.strike = lower.contains("line-through");
        }
        "color" => format.font.color = parse_color(value),
        "background" | "background-color" => format.fill = lower.split_whitespace().find_map(parse_color).map_or(Fill::None, Fill::Solid),
        "font-size" => {
            if let Some(size) = points(&lower).filter(|s| (1.0..=409.0).contains(s)) {
                format.font.size_pt = Some(size);
            }
        }
        "font-family" => {
            let first = value.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
            if !first.is_empty() && !matches!(first.to_ascii_lowercase().as_str(), "sans-serif" | "serif" | "monospace" | "inherit") {
                format.font.name = Some(first.to_string());
            }
        }
        "text-align" => {
            format.alignment.h = match lower.as_str() {
                "left" => Some(HAlign::Left),
                "center" => Some(HAlign::Center),
                "right" => Some(HAlign::Right),
                "justify" => Some(HAlign::Justify),
                _ => None,
            }
        }
        "vertical-align" => {
            format.alignment.v = match lower.as_str() {
                "top" => Some(VAlign::Top),
                "middle" => Some(VAlign::Center),
                _ => None,
            }
        }
        "white-space" => format.alignment.wrap_text = matches!(lower.as_str(), "normal" | "pre-wrap" | "break-spaces"),
        "border" => {
            let edge = border_edge(value);
            let b = &mut format.border;
            (b.top, b.right, b.bottom, b.left) = (edge.clone(), edge.clone(), edge.clone(), edge);
        }
        "border-top" => format.border.top = border_edge(value),
        "border-right" => format.border.right = border_edge(value),
        "border-bottom" => format.border.bottom = border_edge(value),
        "border-left" => format.border.left = border_edge(value),
        "mso-number-format" => format.number_format = number_format(value),
        _ => {}
    }
}

fn json_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let at = json.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = json[at..].trim_start();
    if let Some(quoted) = rest.strip_prefix('"') {
        let bytes = quoted.as_bytes();
        let mut end = 0;
        while end < bytes.len() && bytes[end] != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        return Some(&quoted[..end.min(quoted.len())]);
    }
    Some(rest[..rest.find([',', '}']).unwrap_or(rest.len())].trim())
}

fn value_of(attrs: &str, text: &str) -> CellValue {
    if let Some(number) = attr(attrs, "x:num") {
        let source = if number.is_empty() { text } else { &number };
        if let Ok(value) = source.trim().parse() {
            return CellValue::Number { value };
        }
    }
    if let Some(flag) = attr(attrs, "x:bool") {
        return CellValue::Bool { value: flag.eq_ignore_ascii_case("true") };
    }
    if let Some(sheets) = attr(attrs, "data-sheets-value") {
        match json_field(&sheets, "1") {
            Some("3") => {
                if let Some(value) = json_field(&sheets, "3").and_then(|n| n.parse().ok()) {
                    return CellValue::Number { value };
                }
            }
            Some("4") => return CellValue::Bool { value: json_field(&sheets, "4") == Some("1") },
            _ => {}
        }
    }
    if text.is_empty() {
        return CellValue::Empty;
    }
    if attr(attrs, "x:str").is_none()
        && let Ok(value) = text.trim().parse::<f64>()
    {
        return CellValue::Number { value };
    }
    CellValue::Text { value: text.to_string() }
}

fn cell_text(inner: &str) -> String {
    let mut raw = String::new();
    let mut last = 0;
    for (at, tag, after) in tags(inner) {
        raw.push_str(&inner[last..at]);
        if tag.name == "br" {
            raw.push('\u{1}');
        }
        last = after;
    }
    raw.push_str(&inner[last..]);
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    decode(&collapsed).replace('\u{a0}', " ").replace(" \u{1} ", "\n").replace(['\u{1}'], "\n").trim().to_string()
}

struct Raw {
    row: u32,
    col: u32,
    rows: u32,
    cols: u32,
    format: CellFormat,
    value: CellValue,
}

struct Builder<'a> {
    html: &'a str,
    rules: HashMap<String, Vec<(String, String)>>,
    raws: Vec<Raw>,
    taken: HashSet<(u32, u32)>,
    row: Option<u32>,
    col: u32,
    open: Option<(&'a str, usize)>,
}

impl Builder<'_> {
    fn finish(&mut self, end: usize) {
        let (Some((attrs, start)), Some(row)) = (self.open.take(), self.row) else { return };
        while self.taken.contains(&(row, self.col)) {
            self.col += 1;
        }
        let span = |name: &str| attr(attrs, name).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 1000);
        let (rows, cols) = (span("rowspan"), span("colspan"));
        let mut decls = self.rules.get("td").cloned().unwrap_or_default();
        for class in attr(attrs, "class").unwrap_or_default().split_whitespace() {
            let class = class.to_ascii_lowercase();
            for selector in [format!(".{class}"), format!("td.{class}")] {
                decls.extend(self.rules.get(&selector).cloned().unwrap_or_default());
            }
        }
        decls.extend(declarations(&attr(attrs, "style").unwrap_or_default()));
        if let Some(align) = attr(attrs, "align") {
            decls.push(("text-align".into(), align));
        }
        let mut format = CellFormat::default();
        for (name, value) in &decls {
            apply(&mut format, name, value);
        }
        if let Some(pattern) = attr(attrs, "data-sheets-numberformat").and_then(|j| json_field(&j, "2").map(|p| p.replace("\\\"", "\""))) {
            format.number_format = NumberFormat::Custom { pattern };
        }
        for r in row..row + rows {
            for c in self.col..self.col + cols {
                self.taken.insert((r, c));
            }
        }
        let value = value_of(attrs, &cell_text(&self.html[start..end]));
        self.raws.push(Raw { row, col: self.col, rows, cols, format, value });
        self.col += cols;
    }
}

pub fn parse(html: &str) -> Option<Pasted> {
    let rules = style_rules(html);
    let html = &html[html.to_ascii_lowercase().find("<table")?..];
    let mut b = Builder { html, rules, raws: Vec::new(), taken: HashSet::new(), row: None, col: 0, open: None };
    for (at, tag, after) in tags(html) {
        match (tag.name.as_str(), tag.closing) {
            ("tr", false) => {
                b.finish(at);
                b.row = Some(b.row.map_or(0, |r| r + 1));
                b.col = 0;
            }
            ("td" | "th", false) => {
                b.finish(at);
                b.open = b.row.map(|_| (tag.attrs, after));
            }
            ("td" | "th" | "tr", true) => b.finish(at),
            ("table", true) => break,
            _ => {}
        }
    }
    let rows = b.raws.iter().map(|r| r.row + r.rows).max()?;
    let cols = b.raws.iter().map(|r| r.col + r.cols).max()?;
    if rows as u64 * cols as u64 > 100_000 {
        return None;
    }
    let mut cells: Vec<PastedCell> = (0..rows * cols).map(|_| PastedCell { value: CellValue::Empty, format: CellFormat::default() }).collect();
    let mut merges = Vec::new();
    for raw in b.raws {
        for r in raw.row..raw.row + raw.rows {
            for c in raw.col..raw.col + raw.cols {
                cells[(r * cols + c) as usize].format = raw.format.clone();
            }
        }
        if raw.rows > 1 || raw.cols > 1 {
            merges.push(CellRange::new(CellRef::new(raw.row, raw.col), CellRef::new(raw.row + raw.rows - 1, raw.col + raw.cols - 1)));
        }
        cells[(raw.row * cols + raw.col) as usize].value = raw.value;
    }
    Some(Pasted { rows, cols, cells, merges })
}
