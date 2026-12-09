#[expect(dead_code, unused_variables, reason = "interface for M6, unused until that ticket lands")]
pub mod blocks;
pub mod doc;
#[expect(dead_code, unused_variables, reason = "interface for M7, unused until that ticket lands")]
pub mod editor;
#[cfg_attr(not(test), expect(dead_code, reason = "the code-block highlighter for M7, unused until that ticket lands"))]
pub mod highlight;
#[cfg_attr(not(test), expect(dead_code, reason = "parsed blocks are used from M6"))]
pub mod parse;
#[expect(dead_code, reason = "the link and image policy for M7, unused until that ticket lands")]
pub mod resources;
pub mod view;
