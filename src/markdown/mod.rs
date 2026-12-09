#[cfg_attr(not(test), expect(dead_code, reason = "the block model is driven by the M7 editor, unused until that ticket lands"))]
pub mod blocks;
pub mod doc;
#[expect(dead_code, unused_variables, reason = "interface for M7, unused until that ticket lands")]
pub mod editor;
#[cfg_attr(not(test), expect(dead_code, reason = "the code-block highlighter for M7, unused until that ticket lands"))]
pub mod highlight;
#[cfg_attr(not(test), expect(dead_code, reason = "parsed blocks feed the block model, unused until M7 drives it"))]
pub mod parse;
#[expect(dead_code, reason = "the link and image policy for M7, unused until that ticket lands")]
pub mod resources;
pub mod view;
#[cfg_attr(not(test), expect(dead_code, reason = "writes blocks for the block model, unused until M7 drives it"))]
pub mod write;
