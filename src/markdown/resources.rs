use std::path::{Path, PathBuf};
use std::sync::Arc;

use zgx::image::ImageData;

pub enum Target {
    Web(String),
    Mail(String),
    Anchor(String),
    Document(PathBuf),
    LocalFile(PathBuf),
    Network(String),
    Blocked(String),
}

pub enum ImageSource {
    Local(PathBuf),
    Remote { url: String, host: String },
    Blocked(String),
}

pub fn classify(href: &str, base: &Path) -> Target {
    todo!("M4")
}

pub fn image_source(src: &str, base: &Path) -> ImageSource {
    todo!("M4")
}

pub fn load_local(path: &Path) -> Result<Arc<ImageData>, String> {
    todo!("M4")
}

pub fn fetch_remote(url: &str) -> Result<Arc<ImageData>, String> {
    todo!("M4")
}
