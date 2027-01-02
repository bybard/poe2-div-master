use serde::{Deserialize, Serialize};
use std::time::Duration;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/bybard/poe2-div-master/releases/latest";
const RELEASE_ASSET: &str = "Bards-Div-Master.exe";
const USER_AGENT: &str = concat!("Bards-Div-Master/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdateNotice {
    pub version: String,
    pub download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub async fn check_for_update() -> Option<UpdateNotice> {
    let http = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let response = http
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let release = response.json::<GithubRelease>().await.ok()?;
    notice_if_newer(env!("CARGO_PKG_VERSION"), &release)
}

fn notice_if_newer(current: &str, release: &GithubRelease) -> Option<UpdateNotice> {
    let latest = normalize_version(&release.tag_name)?;
    let current = normalize_version(current)?;
    if !is_newer(&latest, &current) {
        return None;
    }
    let download_url = release
        .assets
        .iter()
        .find(|asset| asset.name == RELEASE_ASSET)
        .map(|asset| asset.browser_download_url.clone())
        .or_else(|| {
            release
                .assets
                .first()
                .map(|asset| asset.browser_download_url.clone())
        })
        .or_else(|| release.html_url.clone())?;
    Some(UpdateNotice {
        version: latest,
        download_url,
    })
}

fn normalize_version(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    parse_version(trimmed)?;
    Some(trimmed.to_string())
}

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let core = value.split(['-', '+']).next().unwrap_or(value);
    let parts: Option<Vec<u64>> = core.split('.').map(|part| part.parse().ok()).collect();
    let parts = parts?;
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn is_newer(latest: &str, current: &str) -> bool {
    let Some(latest_parts) = parse_version(latest) else {
        return false;
    };
    let Some(current_parts) = parse_version(current) else {
        return false;
    };
    let len = latest_parts.len().max(current_parts.len());
    for index in 0..len {
        let left = latest_parts.get(index).copied().unwrap_or(0);
        let right = current_parts.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, asset: Option<&str>) -> GithubRelease {
        GithubRelease {
            tag_name: tag.to_string(),
            html_url: Some(format!(
                "https://github.com/bybard/poe2-div-master/releases/tag/{tag}"
            )),
            assets: asset
                .map(|url| {
                    vec![GithubAsset {
                        name: RELEASE_ASSET.to_string(),
                        browser_download_url: url.to_string(),
                    }]
                })
                .unwrap_or_default(),
        }
    }

    #[test]
    fn newer_release_returns_download_notice() {
        let notice = notice_if_newer(
            "0.1.0",
            &release(
                "v0.1.1",
                Some("https://github.com/bybard/poe2-div-master/releases/download/v0.1.1/Bards-Div-Master.exe"),
            ),
        )
        .expect("newer release");
        assert_eq!(notice.version, "0.1.1");
        assert_eq!(
            notice.download_url,
            "https://github.com/bybard/poe2-div-master/releases/download/v0.1.1/Bards-Div-Master.exe"
        );
    }

    #[test]
    fn current_or_older_release_returns_nothing() {
        assert_eq!(
            notice_if_newer("0.1.0", &release("v0.1.0", Some("https://example.invalid/app.exe"))),
            None
        );
        assert_eq!(
            notice_if_newer("0.1.1", &release("v0.1.0", Some("https://example.invalid/app.exe"))),
            None
        );
    }

    #[test]
    fn invalid_tag_returns_nothing() {
        assert_eq!(
            notice_if_newer("0.1.0", &release("latest", Some("https://example.invalid/app.exe"))),
            None
        );
    }

    #[test]
    fn missing_asset_falls_back_to_release_page() {
        let notice = notice_if_newer("0.1.0", &release("v0.2.0", None)).expect("release page");
        assert_eq!(
            notice.download_url,
            "https://github.com/bybard/poe2-div-master/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn version_compare_handles_padding_and_prefix() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("0.2", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert_eq!(normalize_version("v0.1.1").as_deref(), Some("0.1.1"));
    }
}
