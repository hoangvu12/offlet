use std::path::Path;

use crate::app::Problem;

pub struct Source {
    pub text: String,
}

pub fn read(bytes: &[u8], _name: &str) -> Result<Source, Problem> {
    Ok(Source { text: String::from_utf8_lossy(bytes).into_owned() })
}

#[expect(dead_code, unused_variables, reason = "interface for M2, unused until that ticket lands")]
pub fn encode(text: &str, like: &Source) -> Vec<u8> {
    todo!("M2")
}

#[expect(dead_code, unused_variables, reason = "interface for M2, unused until that ticket lands")]
pub fn changed_on_disk(path: &Path, source: &Source) -> bool {
    todo!("M2")
}
