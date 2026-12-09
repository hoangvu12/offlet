use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use zgx::image::ImageData;

use crate::format::Format;

const MAX_LOCAL_BYTES: u64 = 32 << 20;
const MAX_REMOTE_BYTES: u64 = 20 << 20;

#[derive(Debug, PartialEq)]
pub enum Target {
    Web(String),
    Mail(String),
    Anchor(String),
    Document(PathBuf),
    LocalFile(PathBuf),
    Network(String),
    Blocked(String),
}

#[derive(Debug, PartialEq)]
pub enum ImageSource {
    Local(PathBuf),
    Remote { url: String, host: String },
    Blocked(String),
}

enum Place {
    Local(PathBuf),
    Network,
    Invalid,
}

pub fn classify(href: &str, folder: &Path) -> Target {
    let href = href.trim();
    if href.is_empty() || href.chars().any(char::is_control) {
        return Target::Blocked(href.into());
    }
    if let Some(fragment) = href.strip_prefix('#') {
        return match decode(fragment) {
            Some(anchor) => Target::Anchor(anchor),
            None => Target::Blocked(href.into()),
        };
    }
    let place = match scheme(href).as_deref() {
        Some("http" | "https") if web_host(href).is_some() => return Target::Web(href.into()),
        Some("mailto") => return Target::Mail(href.into()),
        Some("file") => file_url(href, folder),
        _ => local(href, folder),
    };
    match place {
        Place::Local(path) if Format::of(&path).is_some() => Target::Document(path),
        Place::Local(path) => Target::LocalFile(path),
        Place::Network => Target::Network(href.into()),
        Place::Invalid => Target::Blocked(href.into()),
    }
}

pub fn image_source(src: &str, folder: &Path) -> ImageSource {
    let src = src.trim();
    if src.is_empty() || src.chars().any(char::is_control) {
        return ImageSource::Blocked(src.into());
    }
    let place = match scheme(src).as_deref() {
        Some("http" | "https") => {
            return match web_host(src) {
                Some(host) => ImageSource::Remote { url: src.into(), host },
                None => ImageSource::Blocked(src.into()),
            };
        }
        Some("file") => file_url(src, folder),
        _ => local(src, folder),
    };
    match place {
        Place::Local(path) if path.starts_with(folder) => ImageSource::Local(path),
        _ => ImageSource::Blocked(src.into()),
    }
}

pub fn load_local(path: &Path, folder: &Path) -> Result<Arc<ImageData>, String> {
    let outside = || "the image isn't in the document's folder".to_string();
    if !on_disk(path) || !on_disk(folder) || !path.starts_with(folder) {
        return Err(outside());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(folder.canonicalize().map_err(|e| e.to_string())?) {
        return Err(outside());
    }
    let file = std::fs::File::open(&real).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_LOCAL_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_LOCAL_BYTES {
        return Err("the image is larger than 32 MB".into());
    }
    zgx_gpu::assets::decode_image(&bytes).map_err(|e| e.0)
}

pub fn fetch_remote(url: &str, allowed: &HashSet<String>) -> Result<Arc<ImageData>, String> {
    let ImageSource::Remote { host, .. } = image_source(url, Path::new("")) else {
        return Err("only http and https images can be fetched".into());
    };
    if !allowed.contains(&host) {
        return Err(format!("images from {host} aren't allowed yet"));
    }
    let agent: Agent = Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("offlet")
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    if !response.body().mime_type().is_some_and(|mime| mime.starts_with("image/")) {
        return Err(format!("{host} didn't send an image"));
    }
    let bytes = response.body_mut().with_config().limit(MAX_REMOTE_BYTES).read_to_vec().map_err(|e| e.to_string())?;
    zgx_gpu::assets::decode_image(&bytes).map_err(|e| e.0)
}

fn scheme(href: &str) -> Option<String> {
    let (scheme, _) = href.split_once(':')?;
    let mut chars = scheme.chars();
    let valid = chars.next()?.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    (valid && scheme.len() > 1).then(|| scheme.to_ascii_lowercase())
}

fn web_host(url: &str) -> Option<String> {
    let (_, rest) = url.split_once(':')?;
    let authority = rest.strip_prefix("//")?.split(['/', '?', '#']).next()?;
    if authority.contains(['@', '\\']) {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (address, after) = v6.split_once(']')?;
            if address.is_empty() || !address.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
                return None;
            }
            (&authority[..address.len() + 2], after.strip_prefix(':').unwrap_or(after))
        }
        None => {
            let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
            if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
                return None;
            }
            (host, port)
        }
    };
    port.chars().all(|c| c.is_ascii_digit()).then(|| host.to_ascii_lowercase())
}

fn file_url(url: &str, folder: &Path) -> Place {
    let rest = &url["file:".len()..];
    let Some(rest) = rest.strip_prefix("//") else {
        return local(rest, folder);
    };
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return Place::Network;
    }
    let path = path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':')).unwrap_or(path);
    local(path, folder)
}

fn local(href: &str, folder: &Path) -> Place {
    let href = href.split(['#', '?']).next().unwrap_or_default();
    let Some(decoded) = decode(href) else { return Place::Invalid };
    let decoded = decoded.replace('/', "\\");
    if decoded.starts_with("\\\\") {
        return Place::Network;
    }
    let drive = decoded.as_bytes().get(1) == Some(&b':') && decoded.as_bytes()[0].is_ascii_alphabetic();
    let names = if drive { &decoded[2..] } else { &decoded[..] };
    if names.contains([':', '*', '?', '"', '<', '>', '|']) || decoded.chars().any(char::is_control) {
        return Place::Invalid;
    }
    let mut path = PathBuf::new();
    for component in folder.join(&decoded).components() {
        match component {
            Component::Prefix(prefix) if !matches!(prefix.kind(), Prefix::Disk(_)) => return Place::Network,
            Component::ParentDir => {
                path.pop();
            }
            other => path.push(other),
        }
    }
    if on_disk(&path) { Place::Local(path) } else { Place::Invalid }
}

fn on_disk(path: &Path) -> bool {
    let mut components = path.components();
    matches!(components.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        && components.next() == Some(Component::RootDir)
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"C:\notes\project";

    fn link(href: &str) -> Target {
        classify(href, Path::new(FOLDER))
    }

    fn image(src: &str) -> ImageSource {
        image_source(src, Path::new(FOLDER))
    }

    #[test]
    fn web_and_mail_links_go_to_the_shell() {
        assert_eq!(link("https://example.com/a?b#c"), Target::Web("https://example.com/a?b#c".into()));
        assert_eq!(link("HTTP://Example.com"), Target::Web("HTTP://Example.com".into()));
        assert_eq!(link("mailto:a@example.com"), Target::Mail("mailto:a@example.com".into()));
    }

    #[test]
    fn heading_links_are_anchors() {
        assert_eq!(link("#install-steps"), Target::Anchor("install-steps".into()));
        assert_eq!(link("#t%C3%AAn"), Target::Anchor("tên".into()));
    }

    #[test]
    fn markdown_and_office_links_open_in_offlet() {
        assert_eq!(link("guide.md"), Target::Document(r"C:\notes\project\guide.md".into()));
        assert_eq!(link("../shared/Plan%20B.DOCX#part-2"), Target::Document(r"C:\notes\shared\Plan B.DOCX".into()));
        assert_eq!(link("file:///C:/notes/other.xlsx"), Target::Document(r"C:\notes\other.xlsx".into()));
        assert_eq!(link("file://localhost/C:/a.pdf"), Target::Document(r"C:\a.pdf".into()));
        assert_eq!(link("/top.md"), Target::Document(r"C:\top.md".into()));
    }

    #[test]
    fn other_local_files_are_never_documents() {
        for (href, path) in [
            ("tools/setup.exe", r"C:\notes\project\tools\setup.exe"),
            ("run.bat", r"C:\notes\project\run.bat"),
            ("Shortcut.lnk", r"C:\notes\project\Shortcut.lnk"),
            ("evil.md.ps1", r"C:\notes\project\evil.md.ps1"),
            ("C:/Windows/System32/calc.exe", r"C:\Windows\System32\calc.exe"),
            ("file:///C:/Windows/System32/cmd.exe", r"C:\Windows\System32\cmd.exe"),
            ("..", r"C:\notes"),
        ] {
            assert_eq!(link(href), Target::LocalFile(path.into()), "{href}");
        }
    }

    #[test]
    fn network_paths_are_copy_only() {
        for href in [
            r"\\attacker\share\doc.md",
            "//attacker/share/doc.md",
            r"/\attacker\share",
            r"\\?\UNC\attacker\share\x.md",
            r"\\?\C:\notes\x.md",
            r"\\.\pipe\x",
            "%5C%5Cattacker%5Cshare%5Cdoc.md",
            "%2F%2Fattacker/share",
            "file://attacker/share/doc.md",
            "FILE://attacker/share",
            "file:////attacker/share/doc.md",
            "file:///%5C%5Cattacker/share",
            "file:%5C%5Cattacker%5Cs",
        ] {
            assert_eq!(link(href), Target::Network(href.into()), "{href}");
        }
    }

    #[test]
    fn relative_links_from_a_network_document_stay_copy_only() {
        assert_eq!(classify("a.md", Path::new(r"\\server\share\docs")), Target::Network("a.md".into()));
    }

    #[test]
    fn parent_steps_cannot_climb_into_a_network_path() {
        assert_eq!(link("../../../../../../attacker/share/x.md"), Target::Document(r"C:\attacker\share\x.md".into()));
        assert_eq!(link(r"..\..\..\..\..\..\\attacker\share"), Target::LocalFile(r"C:\attacker\share".into()));
    }

    #[test]
    fn other_schemes_and_malformed_links_are_blocked() {
        for href in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " javascript:alert(1)",
            "java\tscript:alert(1)",
            "vbscript:msgbox",
            "data:text/html,<script>",
            "ms-msdt:/id",
            "search-ms:query=x",
            "shell:startup",
            "smb://attacker/share",
            "%6Aavascript:alert(1)",
            "notes.txt:hidden.exe",
            "C:relative.md",
            "a%00.md",
            "a%ZZ.md",
            "%FF.md",
            "http://user@attacker.com",
            r"http://evil.com\@good.com",
            "https:example.com",
            "http://",
            "",
        ] {
            assert_eq!(link(href), Target::Blocked(href.trim().into()), "{href}");
        }
    }

    #[test]
    fn images_inside_the_document_folder_are_local() {
        assert_eq!(image("img/a.png"), ImageSource::Local(r"C:\notes\project\img\a.png".into()));
        assert_eq!(image("./img/../b.jpg"), ImageSource::Local(r"C:\notes\project\b.jpg".into()));
        assert_eq!(image(r"C:\notes\project\c.gif"), ImageSource::Local(r"C:\notes\project\c.gif".into()));
    }

    #[test]
    fn images_outside_the_document_folder_are_blocked() {
        for src in [
            "../secret.png",
            "../project-other/x.png",
            "/x.png",
            r"C:\Users\me\Pictures\x.png",
            "file:///C:/x.png",
            r"\\attacker\share\x.png",
            "//attacker/x.png",
            "file://attacker/x.png",
            r"\\?\C:\notes\project\x.png",
            "%5C%5Cattacker%5Cx.png",
            "data:image/png;base64,AAAA",
            "javascript:x",
        ] {
            assert_eq!(image(src), ImageSource::Blocked(src.into()), "{src}");
        }
    }

    #[test]
    fn remote_images_name_their_host() {
        assert_eq!(
            image("https://CDN.Example.com:8443/a.png"),
            ImageSource::Remote { url: "https://CDN.Example.com:8443/a.png".into(), host: "cdn.example.com".into() }
        );
        assert_eq!(image("http://[::1]/a.png"), ImageSource::Remote { url: "http://[::1]/a.png".into(), host: "[::1]".into() });
        assert_eq!(image("https://a@b.com/x.png"), ImageSource::Blocked("https://a@b.com/x.png".into()));
        assert_eq!(image("https://b.com:80x/x.png"), ImageSource::Blocked("https://b.com:80x/x.png".into()));
    }

    #[test]
    fn remote_images_need_their_host_allowed() {
        let allowed = HashSet::from(["good.example".to_string()]);
        assert_eq!(fetch_remote("https://other.example/a.png", &allowed).err(), Some("images from other.example aren't allowed yet".into()));
        assert_eq!(fetch_remote("https://good.example/a.png", &HashSet::new()).err(), Some("images from good.example aren't allowed yet".into()));
        assert_eq!(fetch_remote(r"\\good.example\a.png", &allowed).err(), Some("only http and https images can be fetched".into()));
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.write_header().unwrap().write_image_data(&vec![0; (width * height) as usize]).unwrap();
        bytes
    }

    #[test]
    fn local_loader_reads_only_small_images_in_the_folder() {
        let root = std::env::temp_dir().join(format!("offlet-m4-{}", std::process::id()));
        let folder = root.join("doc");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("ok.png"), png(3, 2)).unwrap();
        std::fs::write(folder.join("tall.png"), png(1, 9000)).unwrap();
        std::fs::write(folder.join("huge.png"), vec![0; MAX_LOCAL_BYTES as usize + 1]).unwrap();
        std::fs::write(root.join("outside.png"), png(3, 2)).unwrap();

        let ok = load_local(&folder.join("ok.png"), &folder).unwrap();
        assert_eq!((ok.width(), ok.height()), (3, 2));
        assert!(load_local(&folder.join("tall.png"), &folder).is_err());
        assert_eq!(load_local(&folder.join("huge.png"), &folder).err(), Some("the image is larger than 32 MB".into()));
        let outside = Some("the image isn't in the document's folder".to_string());
        assert_eq!(load_local(&root.join("outside.png"), &folder).err(), outside);
        assert_eq!(load_local(&folder.join("..").join("outside.png"), &folder).err(), outside);
        assert_eq!(load_local(Path::new(r"\\attacker\share\x.png"), Path::new(r"\\attacker\share")).err(), outside);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
