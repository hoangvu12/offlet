use std::ops::Range;

use zgx::scene::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Punctuation,
}

pub fn highlight(language: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    todo!("M5")
}

pub fn color(token: Token, dark: bool) -> Color {
    todo!("M5")
}
