use crate::models::UpdateChannel;
use semver::Version;
use serde::Deserialize;
use std::time::Duration;

use super::UpdateFailure;

const RELEASES: &str = "https://github.com/deviffyy/OpenQuota/releases";
const INDEX: &str = "https://api.github.com/repos/deviffyy/OpenQuota/releases?per_page=30";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
}

impl UpdateChannel {
    pub(super) fn page(self) -> &'static str {
        match self {
            Self::Stable => "https://github.com/deviffyy/OpenQuota/releases/latest",
            Self::Beta => RELEASES,
        }
    }

    pub(super) fn accepts(self, version: &Version) -> bool {
        if !version.build.is_empty() {
            return false;
        }
        version.pre.is_empty()
            || (self == Self::Beta
                && version
                    .pre
                    .as_str()
                    .strip_prefix("beta.")
                    .is_some_and(|n| n.parse::<u32>().is_ok_and(|v| v > 0)))
    }
}

// Only the version is taken from the release index. Never pass an asset URL,
// release title, draft, or an unrelated prerelease through to the updater.
fn latest(releases: Vec<Release>, current: &Version) -> Option<Version> {
    releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
            (!release.draft
                && release.prerelease != version.pre.is_empty()
                && UpdateChannel::Beta.accepts(&version)
                && version.cmp_precedence(current).is_gt()
                && release
                    .assets
                    .iter()
                    .any(|a| a.name == "latest.json" && a.state == "uploaded"))
            .then_some(version)
        })
        .max()
}

pub(super) fn manifest(version: &Version) -> tauri::Url {
    format!("{RELEASES}/download/v{version}/latest.json")
        .parse()
        .expect("fixed GitHub URL and semantic version")
}

pub(super) fn valid_download(version: &str, url: &tauri::Url) -> bool {
    let prefix = format!("{RELEASES}/download/v{version}/");
    url.as_str().strip_prefix(&prefix).is_some_and(|file| {
        !file.contains('/')
            && !file.contains('%')
            && file.contains(&format!("_{version}_"))
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

pub(super) async fn beta_candidate(current: &Version) -> Result<Option<Version>, UpdateFailure> {
    let client = crate::network::configure_update(reqwest::Client::builder())
        .timeout(Duration::from_secs(18))
        .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| unavailable())?;
    query(&client, INDEX, current).await
}

async fn query(
    client: &reqwest::Client,
    index: &str,
    current: &Version,
) -> Result<Option<Version>, UpdateFailure> {
    let response = client.get(index).send().await.map_err(|_| unavailable())?;
    if matches!(response.status().as_u16(), 403 | 429) {
        return Err(UpdateFailure::new(
            "rate_limited",
            "GitHub limited the beta update check.",
            "Wait before checking for updates again.",
            true,
        ));
    }
    let releases = response
        .error_for_status()
        .map_err(|_| unavailable())?
        .json::<Vec<Release>>()
        .await
        .map_err(|_| unavailable())?;
    Ok(latest(releases, current))
}

fn unavailable() -> UpdateFailure {
    UpdateFailure::new(
        "beta_unavailable",
        "Could not check for beta releases.",
        "Try again or open the releases page.",
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, prerelease: bool) -> Release {
        serde_json::from_value(json!({
            "tag_name":tag, "prerelease":prerelease, "draft":false,
            "assets":[{"name":"latest.json","state":"uploaded","browser_download_url":"https://example.invalid/ignore"}]
        })).unwrap()
    }

    #[test]
    fn stable_is_the_default_and_never_offers_a_preview() {
        for settings in [json!({}), json!({"updateChannel":"unknown"})] {
            let settings: crate::models::AppSettings = serde_json::from_value(settings).unwrap();
            assert_eq!(settings.update_channel, UpdateChannel::Stable);
            assert!(serde_json::to_value(settings)
                .unwrap()
                .get("updateChannel")
                .is_none());
        }
        let mut settings: crate::models::AppSettings =
            serde_json::from_value(json!({"updateChannel":"beta"})).unwrap();
        assert_eq!(settings.update_channel, UpdateChannel::Beta);
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["updateChannel"],
            "beta"
        );
        settings.update_channel = UpdateChannel::Stable;
        assert!(!settings
            .update_channel
            .accepts(&Version::parse("1.0.0-beta.2").unwrap()));
        assert!(settings.update_channel.accepts(&Version::new(1, 0, 0)));
    }

    #[test]
    fn beta_checks_choose_by_version_and_skip_drafts_bad_tags_and_missing_manifests() {
        let mut draft = release("v5.0.0-beta.1", true);
        draft.draft = true;
        let mut incomplete = release("v6.0.0", false);
        incomplete.assets[0].state = "starter".into();
        let list = vec![
            draft,
            incomplete,
            release("v2.0.0-beta.10", true),
            release("v2.0.0-beta.9", true),
            release("v3.0.0-beta.0", true),
            release("v4.0.0-beta.12", false),
            release("v3.0.0-nightly", true),
            release("v3.0.0", true),
            release("v3.0.0-beta.1+build", true),
            release("v9.0.0/other", false),
        ];
        let current = Version::new(1, 0, 0);
        let version = latest(list, &current).unwrap();
        assert_eq!(version.to_string(), "2.0.0-beta.10");
        assert_eq!(
            manifest(&version).as_str(),
            "https://github.com/deviffyy/OpenQuota/releases/download/v2.0.0-beta.10/latest.json"
        );
        let stable = latest(vec![release("v2.0.0", false)], &version).unwrap();
        assert_eq!(stable, Version::new(2, 0, 0));
        assert!(latest(
            vec![release("v2.0.0", false), release("v2.0.0-beta.12", true)],
            &stable
        )
        .is_none());
    }

    #[test]
    fn packages_must_belong_to_the_advertised_github_release() {
        let good = "https://github.com/deviffyy/OpenQuota/releases/download/v1.0.0-beta.4/OpenQuota_1.0.0-beta.4_x64-setup.exe";
        let valid = |url: &str| valid_download("1.0.0-beta.4", &url.parse().unwrap());
        assert!(valid(good));
        for invalid in [
            good.replace("https:", "http:"),
            good.replace("github.com", "example.invalid"),
            good.replace("OpenQuota_1", "OpenQuota_2"),
            good.replace("/v1", "/v2"),
            format!("{good}?redirect=foo"),
        ] {
            assert!(!valid(&invalid));
        }
    }

    #[test]
    fn local_index_distinguishes_no_beta_from_throttling_and_broken_responses() {
        tauri::async_runtime::block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap();
            for (code, body, result) in [
                (200, "[]", "none"),
                (200, "invalid", "beta_unavailable"),
                (429, "{}", "rate_limited"),
                (500, "[]", "beta_unavailable"),
            ] {
                let url = crate::providers::test_http::serve_once(code, &[], body);
                let response = query(&client, &url, &Version::new(1, 0, 0)).await;
                assert_eq!(
                    response.map(|_| "none").unwrap_or_else(|err| err.code),
                    result
                );
            }
        })
    }
}
