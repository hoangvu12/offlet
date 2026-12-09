use std::collections::HashMap;
use std::sync::Arc;

use docx_edit::ListKind;
use yrs::Any;

use super::engine::{Attrs, ClipParagraph as Paragraph, Piece};
use crate::xlsx::html::{self as markup, Tag};

pub fn plain(paragraphs: &[Paragraph]) -> String {
    paragraphs
        .iter()
        .map(|paragraph| {
            paragraph
                .pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Text(text, _) => text.as_str(),
                    Piece::Break => "\n",
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

pub fn same_text(a: &str, b: &str) -> bool {
    let tidy = |text: &str| text.replace("\r\n", "\n").trim_end_matches('\n').to_owned();
    tidy(a) == tidy(b)
}

pub fn html(paragraphs: &[Paragraph]) -> String {
    let mut out = String::new();
    let mut open: Option<ListKind> = None;
    for paragraph in paragraphs {
        if open != paragraph.list {
            out.push_str(match open {
                Some(ListKind::Numbered) => "</ol>",
                Some(_) => "</ul>",
                None => "",
            });
            out.push_str(match paragraph.list {
                Some(ListKind::Numbered) => "<ol>",
                Some(_) => "<ul>",
                None => "",
            });
            open = paragraph.list;
        }
        let tag = if paragraph.list.is_some() { "li" } else { "p" };
        out.push_str(&format!("<{tag}>"));
        for piece in &paragraph.pieces {
            match piece {
                Piece::Break => out.push_str("<br>"),
                Piece::Text(text, attrs) => out.push_str(&styled(&markup::escape(text), attrs)),
            }
        }
        out.push_str(&format!("</{tag}>"));
    }
    out.push_str(match open {
        Some(ListKind::Numbered) => "</ol>",
        Some(_) => "</ul>",
        None => "",
    });
    out
}

fn styled(text: &str, attrs: &Attrs) -> String {
    let on = |key: &str| attrs.get(key).is_some_and(|value| *value != Any::Bool(false) && *value != Any::Null);
    let mut text = text.to_owned();
    for (key, tag) in [("bold", "b"), ("italic", "i"), ("strike", "s"), ("superscript", "sup"), ("subscript", "sub")] {
        if on(key) {
            text = format!("<{tag}>{text}</{tag}>");
        }
    }
    if underlined(attrs) {
        text = format!("<u>{text}</u>");
    }
    match field(attrs.get("hyperlink"), "href") {
        Some(href) => format!("<a href=\"{}\">{text}</a>", markup::escape(&href)),
        None => text,
    }
}

fn underlined(attrs: &Attrs) -> bool {
    field(attrs.get("underline"), "style").is_some_and(|style| style != "none")
}

fn field(value: Option<&Any>, key: &str) -> Option<String> {
    match value? {
        Any::Map(map) => match map.get(key)? {
            Any::String(text) => Some(text.to_string()),
            _ => None,
        },
        _ => None,
    }
}

pub fn from_text(text: &str) -> Vec<Paragraph> {
    text.trim_end_matches(['\r', '\n'])
        .split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let mut pieces = Vec::new();
            for (index, part) in line.split('\u{b}').enumerate() {
                if index > 0 {
                    pieces.push(Piece::Break);
                }
                let part: String = part.chars().filter(|c| *c == '\t' || !c.is_control()).collect();
                if !part.is_empty() {
                    pieces.push(Piece::Text(part, Attrs::new()));
                }
            }
            Paragraph { pieces, list: None }
        })
        .collect()
}

const SKIPPED: [&str; 6] = ["head", "style", "script", "title", "xml", "template"];
const BLOCKS: [&str; 19] = [
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "ul", "ol", "blockquote", "pre", "tr", "table", "section",
    "article", "header", "footer",
];

struct Reader {
    paragraphs: Vec<Paragraph>,
    current: Paragraph,
    lists: Vec<ListKind>,
    open: Vec<(String, Attrs)>,
    preformatted: usize,
}

impl Reader {
    fn end_paragraph(&mut self) {
        if let Some(Piece::Text(text, _)) = self.current.pieces.last_mut() {
            let kept = text.trim_end_matches(' ').len();
            text.truncate(kept);
            if text.is_empty() {
                self.current.pieces.pop();
            }
        }
        let paragraph = std::mem::take(&mut self.current);
        if !paragraph.pieces.is_empty() {
            self.paragraphs.push(paragraph);
        }
        self.current.list = self.lists.last().copied();
    }

    fn attrs(&self) -> Attrs {
        let mut attrs = Attrs::new();
        for (_, overlay) in &self.open {
            attrs.extend(overlay.iter().map(|(key, value)| (key.clone(), value.clone())));
        }
        attrs
    }

    fn text(&mut self, raw: &str) {
        let decoded = markup::decode(raw);
        let text = if self.preformatted > 0 {
            decoded.replace("\r\n", "\n")
        } else {
            let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = decoded.starts_with(char::is_whitespace) && !collapsed.is_empty();
            let trail = decoded.ends_with(char::is_whitespace);
            let mut text = String::new();
            if lead || (collapsed.is_empty() && trail) {
                text.push(' ');
            }
            text.push_str(&collapsed);
            if trail && !collapsed.is_empty() {
                text.push(' ');
            }
            text
        };
        let attrs = self.attrs();
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.current.pieces.push(Piece::Break);
            }
            let after_space = match self.current.pieces.last() {
                Some(Piece::Text(text, _)) => text.ends_with(' '),
                _ => true,
            };
            let line = if after_space && self.preformatted == 0 { line.trim_start_matches(' ') } else { line };
            if line.is_empty() {
                continue;
            }
            match self.current.pieces.last_mut() {
                Some(Piece::Text(text, same)) if *same == attrs => text.push_str(line),
                _ => self.current.pieces.push(Piece::Text(line.to_owned(), attrs.clone())),
            }
        }
    }

    fn open(&mut self, tag: &Tag) {
        let mut overlay = Attrs::new();
        let flag = |overlay: &mut Attrs, key: &str, on: bool| {
            overlay.insert(key.to_owned(), Any::Bool(on));
        };
        match tag.name.as_str() {
            "b" | "strong" => flag(&mut overlay, "bold", true),
            "i" | "em" => flag(&mut overlay, "italic", true),
            "u" | "ins" => {
                overlay.insert("underline".to_owned(), map(&[("style", "single")]));
            }
            "s" | "strike" | "del" => {
                overlay.insert("strike".to_owned(), Any::Map(Arc::new(HashMap::from([("double".to_owned(), Any::Bool(false))]))));
            }
            "sup" => flag(&mut overlay, "superscript", true),
            "sub" => flag(&mut overlay, "subscript", true),
            "a" => {
                if let Some(href) = markup::attr(tag.attrs, "href").filter(|href| !href.trim().is_empty()) {
                    overlay.insert("hyperlink".to_owned(), map(&[("href", href.trim())]));
                    overlay.insert("runStyle".to_owned(), map(&[("styleId", "Hyperlink")]));
                }
            }
            _ => {}
        }
        for (name, value) in markup::attr(tag.attrs, "style").map(|style| markup::declarations(&style)).unwrap_or_default() {
            let value = value.to_ascii_lowercase();
            match name.as_str() {
                "font-weight" => {
                    let weight = match value.as_str() {
                        "bold" | "bolder" => 700,
                        "normal" | "lighter" => 400,
                        number => number.parse().unwrap_or(400),
                    };
                    flag(&mut overlay, "bold", weight >= 600);
                }
                "font-style" => flag(&mut overlay, "italic", value.contains("italic") || value.contains("oblique")),
                "text-decoration" | "text-decoration-line" => {
                    if value.contains("underline") {
                        overlay.insert("underline".to_owned(), map(&[("style", "single")]));
                    }
                    if value.contains("line-through") {
                        overlay.insert("strike".to_owned(), Any::Map(Arc::new(HashMap::from([("double".to_owned(), Any::Bool(false))]))));
                    }
                }
                "vertical-align" if value == "super" => flag(&mut overlay, "superscript", true),
                "vertical-align" if value == "sub" => flag(&mut overlay, "subscript", true),
                _ => {}
            }
        }
        self.open.push((tag.name.clone(), overlay));
    }

    fn close(&mut self, name: &str) {
        if let Some(at) = self.open.iter().rposition(|(open, _)| open == name) {
            self.open.truncate(at);
        }
    }
}

fn map(fields: &[(&str, &str)]) -> Any {
    Any::Map(Arc::new(fields.iter().map(|(key, value)| ((*key).to_owned(), Any::String((*value).into()))).collect()))
}

pub fn from_html(html: &str) -> Vec<Paragraph> {
    let start = html.find("<!--StartFragment-->").map_or(0, |at| at + "<!--StartFragment-->".len());
    let end = html[start..].find("<!--EndFragment-->").map_or(html.len(), |at| start + at);
    let html = &html[start..end];
    let mut reader = Reader { paragraphs: Vec::new(), current: Paragraph::default(), lists: Vec::new(), open: Vec::new(), preformatted: 0 };
    let mut skipping: Option<String> = None;
    let mut at = 0;
    for (open, tag, close) in markup::tags(html) {
        if skipping.is_none() {
            reader.text(&html[at..open]);
        }
        at = close;
        if let Some(skipped) = &skipping {
            if tag.closing && tag.name == *skipped {
                skipping = None;
            }
            continue;
        }
        let name = tag.name.as_str();
        if SKIPPED.contains(&name) && !tag.closing {
            skipping = Some(tag.name.clone());
            continue;
        }
        if name == "br" {
            reader.current.pieces.push(Piece::Break);
            continue;
        }
        if BLOCKS.contains(&name) {
            reader.end_paragraph();
        }
        match (name, tag.closing) {
            ("ul", false) => reader.lists.push(ListKind::Bullet),
            ("ol", false) => reader.lists.push(ListKind::Numbered),
            ("ul" | "ol", true) => {
                reader.lists.pop();
            }
            ("pre", false) => reader.preformatted += 1,
            ("pre", true) => reader.preformatted = reader.preformatted.saturating_sub(1),
            _ => {}
        }
        if BLOCKS.contains(&name) {
            reader.current.list = reader.lists.last().copied().filter(|_| name == "li" && !tag.closing);
        }
        if tag.closing {
            reader.close(name);
        } else if !tag.attrs.trim_end().ends_with('/') {
            reader.open(&tag);
        }
    }
    if skipping.is_none() {
        reader.text(&html[at..]);
    }
    reader.end_paragraph();
    reader.paragraphs
}

#[cfg(test)]
mod tests {
    use docx_edit::ListKind;
    use yrs::Any;

    use super::{Attrs, Paragraph, Piece, from_html, from_text, html, plain};

    fn text(text: &str, keys: &[&str]) -> Piece {
        Piece::Text(text.to_owned(), keys.iter().map(|key| ((*key).to_owned(), Any::Bool(true))).collect())
    }

    fn words(paragraphs: &[Paragraph]) -> Vec<Vec<(String, Vec<String>)>> {
        paragraphs
            .iter()
            .map(|paragraph| {
                paragraph
                    .pieces
                    .iter()
                    .map(|piece| match piece {
                        Piece::Text(text, attrs) => (
                            text.clone(),
                            attrs.iter().filter(|(_, value)| **value != Any::Bool(false)).map(|(key, _)| key.clone()).collect(),
                        ),
                        Piece::Break => ("\n".to_owned(), Vec::new()),
                    })
                    .collect()
            })
            .collect()
    }

    fn piece(text: &str, keys: &[&str]) -> (String, Vec<String>) {
        (text.to_owned(), keys.iter().map(|key| (*key).to_owned()).collect())
    }

    #[test]
    fn copied_paragraphs_become_lines_and_formatted_html() {
        let mut link = Attrs::new();
        link.insert("hyperlink".to_owned(), super::map(&[("href", "https://example.com/?a=1&b=2")]));
        let paragraphs = vec![
            Paragraph { pieces: vec![text("Plain ", &[]), text("bold", &["bold"]), Piece::Break, text("next <line>", &["italic"])], list: None },
            Paragraph { pieces: vec![Piece::Text("link".to_owned(), link)], list: Some(ListKind::Bullet) },
            Paragraph { pieces: vec![text("two", &[])], list: Some(ListKind::Bullet) },
        ];

        assert_eq!(plain(&paragraphs), "Plain bold\nnext <line>\r\nlink\r\ntwo");
        assert_eq!(
            html(&paragraphs),
            "<p>Plain <b>bold</b><br><i>next &lt;line&gt;</i></p><ul><li><a href=\"https://example.com/?a=1&amp;b=2\">link</a></li><li>two</li></ul>"
        );
    }

    #[test]
    fn our_own_html_reads_back_as_the_same_paragraphs() {
        let paragraphs = vec![
            Paragraph { pieces: vec![text("Plain ", &[]), text("bold", &["bold"]), Piece::Break, text("tail", &["italic"])], list: None },
            Paragraph { pieces: vec![text("item", &[])], list: Some(ListKind::Numbered) },
        ];

        assert_eq!(from_html(&html(&paragraphs)), paragraphs);
    }

    #[test]
    fn pasted_text_splits_into_paragraphs_and_line_breaks() {
        let pasted = from_text("one\r\ntwo\u{b}three\n\nfive\tcol\r\n");

        assert_eq!(
            words(&pasted),
            [vec![piece("one", &[])], vec![piece("two", &[]), piece("\n", &[]), piece("three", &[])], vec![], vec![piece("five\tcol", &[])]]
        );
    }

    #[test]
    fn browser_html_keeps_basic_formatting_links_and_lists() {
        let clipboard = "Version:0.9\r\nStartHTML:0\r\n<html><head><style>p{color:red}</style><title>x</title></head><body>\
            <!--StartFragment--><h1>Title</h1>\n<p>Some <b>bold</b>, <em>slanted</em> and\n   <u>under</u> <span style=\"font-weight:700;font-style:italic\">both</span>\
            <a href=\"https://example.com\">link</a>.</p><ul><li>first</li><li>second <s>gone</s></li></ul><ol><li>num</li></ol>\
            <b style=\"font-weight:normal\">not bold</b><br>after<!--EndFragment--></body></html>";

        let pasted = from_html(clipboard);

        assert_eq!(
            words(&pasted),
            [
                vec![piece("Title", &[])],
                vec![
                    piece("Some ", &[]),
                    piece("bold", &["bold"]),
                    piece(", ", &[]),
                    piece("slanted", &["italic"]),
                    piece(" and ", &[]),
                    piece("under", &["underline"]),
                    piece(" ", &[]),
                    piece("both", &["bold", "italic"]),
                    piece("link", &["hyperlink", "runStyle"]),
                    piece(".", &[]),
                ],
                vec![piece("first", &[])],
                vec![piece("second ", &[]), piece("gone", &["strike"])],
                vec![piece("num", &[])],
                vec![piece("not bold", &[]), piece("\n", &[]), piece("after", &[])],
            ]
        );
        let lists: Vec<Option<ListKind>> = pasted.iter().map(|paragraph| paragraph.list).collect();
        assert_eq!(lists, [None, None, Some(ListKind::Bullet), Some(ListKind::Bullet), Some(ListKind::Numbered), None]);
        let Piece::Text(_, link) = &pasted[1].pieces[8] else { panic!() };
        assert_eq!(super::field(link.get("hyperlink"), "href").as_deref(), Some("https://example.com"));
    }
}
