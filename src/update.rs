use std::error::Error;
use std::io::Read;

use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const ENABLED: bool = option_env!("OFFLET_UPDATES").is_some();

const LATEST_RELEASE: &str = "https://api.github.com/repos/hoangvu12/offlet/releases/latest";
const ASSET: &str = "offlet.exe";

fn version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim_start_matches('v').split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

pub fn install_newer() -> Result<Option<String>, Box<dyn Error>> {
    let agent: Agent = Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("offlet-updater")
        .build()
        .into();
    let release: serde_json::Value = agent.get(LATEST_RELEASE).call()?.body_mut().read_json()?;
    let tag = release["tag_name"].as_str().unwrap_or_default();
    if version(tag) <= version(env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let asset = release["assets"].as_array().into_iter().flatten().find(|asset| asset["name"] == ASSET).ok_or("the release has no offlet.exe")?;
    let url = asset["browser_download_url"].as_str().ok_or("offlet.exe has no download link")?;
    let digest = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or("offlet.exe has no checksum")?;
    let mut bytes = Vec::new();
    agent.get(url).call()?.body_mut().as_reader().read_to_end(&mut bytes)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err("the download doesn't match its checksum".into());
    }
    let staged = std::env::current_exe()?.with_extension("download");
    std::fs::write(&staged, &bytes)?;
    let replaced = self_replace::self_replace(&staged);
    std::fs::remove_file(&staged)?;
    replaced?;
    Ok(Some(tag.trim_start_matches('v').to_string()))
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn newer_tags_compare_by_number_not_text() {
        assert!(version("v0.10.0") > version("0.9.3"));
        assert!(version("v1.0.0") > version("0.99.99"));
        assert_eq!(version("v0.2.0"), version("0.2.0"));
    }

    #[test]
    fn an_unreadable_tag_is_never_newer() {
        assert!(version("nightly") < version("0.1.0"));
        assert!(version("v1.2") < version("0.1.0"));
    }
}
