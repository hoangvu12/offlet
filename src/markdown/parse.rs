use std::collections::HashSet;
use std::ops::Range;

use pulldown_cmark::Options;

pub struct Block {
    pub kind: Kind,
    pub depth: u8,
    pub source: Range<usize>,
    pub runs: Vec<Run>,
}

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
    todo!("M3")
}

pub fn slug(heading: &str, taken: &mut HashSet<String>) -> String {
    todo!("M3")
}
