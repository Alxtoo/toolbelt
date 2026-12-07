//! About page (AB-1): the changelog from GitHub's releases API, fetched here rather than in the WebView so the CSP stays
//! closed, cached for the session; and `open_url`, which hands an http(s) link to the default browser.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{State, Url};

const RELEASES: &str = "https://api.github.com/repos/Alxtoo/toolbelt/releases?per_page=20";
const MAX_BODY: usize = 20_000; // chars per release note

#[derive(Default)]
pub struct Changelog(Mutex<Option<Vec<Release>>>);

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Release {
    tag: String,
    name: String,
    date: String, // ISO 8601, empty if unpublished
    body: String, // Markdown, untrusted: the page sanitizes it
    url: String,
    prerelease: bool,
}

#[derive(Deserialize)]
struct Raw {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn parse(json: &str) -> Result<Vec<Release>, String> {
    let raw: Vec<Raw> = serde_json::from_str(json).map_err(|e| format!("Unexpected answer from GitHub: {e}"))?;
    Ok(raw
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| Release {
            name: r.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| r.tag_name.clone()),
            tag: r.tag_name,
            date: r.published_at.unwrap_or_default(),
            body: r.body.unwrap_or_default().chars().take(MAX_BODY).collect(),
            url: r.html_url,
            prerelease: r.prerelease,
        })
        .collect())
}

async fn fetch() -> Result<Vec<Release>, String> {
    // reqwest comes from tauri-plugin-updater (rustls without a built-in provider); install ring like the updater does.
    // Deprecated in rustls 0.23.48 (no post-quantum key exchange), but ring is the only provider in the tree.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = reqwest::Client::builder().user_agent("Toolbelt").timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let res = client
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| if e.is_timeout() { "GitHub didn't answer in time.".to_string() } else { "Couldn't reach GitHub. Are you offline?".to_string() })?;
    match res.status().as_u16() {
        200 => parse(&res.text().await.map_err(|e| e.to_string())?),
        403 | 429 => Err("GitHub's rate limit is reached. Try again in an hour.".into()),
        s => Err(format!("GitHub answered {s}.")),
    }
}

/// Release notes, newest first. Fetched once per run (only when the About page asks), then served from memory.
#[tauri::command]
pub async fn changelog(cache: State<'_, Changelog>) -> Result<Vec<Release>, String> {
    if let Some(r) = cache.0.lock().unwrap().clone() {
        return Ok(r);
    }
    let r = fetch().await?;
    *cache.0.lock().unwrap() = Some(r.clone());
    Ok(r)
}

/// Only absolute http(s) URLs with a host and without credentials; returned re-serialized (percent-encoded).
/// The changelog renderer already keeps only https links; scratchpad notes may hold http ones.
fn checked(url: &str) -> Result<Url, String> {
    let u = Url::parse(url.trim()).map_err(|_| format!("Not a link: {url}"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none_or(str::is_empty) || !u.username().is_empty() || u.password().is_some() {
        return Err(format!("Only http and https links open: {url}"));
    }
    Ok(u)
}

/// Opens a web link in the default browser (About changelog, Ctrl+click in the scratchpad); the WebView never navigates away.
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    use windows::core::{HSTRING, w};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let u = checked(&url)?;
    // ShellExecute returns a value > 32 on success.
    let r = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(u.as_str()), None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err("Couldn't open the browser.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_releases_without_drafts() {
        let json = r#"[
          {"tag_name":"v0.5.0","name":"","body":"- new","published_at":"2026-12-07T10:00:00Z","html_url":"https://github.com/Alxtoo/toolbelt/releases/tag/v0.5.0","draft":false,"prerelease":true,"extra":1},
          {"tag_name":"v0.6.0","name":"Draft","body":null,"published_at":null,"html_url":"https://github.com/x","draft":true},
          {"tag_name":"v0.4.0","name":"Toolbelt 0.4.0","body":null,"published_at":null,"html_url":"https://github.com/y"}
        ]"#;
        let r = parse(json).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].name.as_str(), r[0].body.as_str(), r[0].prerelease), ("v0.5.0", "- new", true), "empty name -> tag");
        assert_eq!((r[1].name.as_str(), r[1].body.as_str(), r[1].date.as_str()), ("Toolbelt 0.4.0", "", ""));
        let long = format!(r#"[{{"tag_name":"v1","body":"{}","html_url":"https://x"}}]"#, "a".repeat(MAX_BODY + 10));
        assert_eq!(parse(&long).unwrap()[0].body.len(), MAX_BODY);
        assert!(parse(r#"{"message":"API rate limit exceeded"}"#).is_err());
    }

    #[test]
    fn only_web_links_open() {
        assert_eq!(checked(" https://github.com/Alxtoo/toolbelt/pull/1 ").unwrap().as_str(), "https://github.com/Alxtoo/toolbelt/pull/1");
        assert_eq!(checked("https://example.com/a b\"c").unwrap().as_str(), "https://example.com/a%20b%22c", "encoded for the shell");
        assert!(checked("http://x.org").is_ok());
        for bad in ["javascript:alert(1)", "file:///C:/Windows/system32/calc.exe", "data:text/html,x", "ms-settings:", "mailto:a@b.c", "https://", "https://user:pw@github.com", "/relative", "", "C:\\x.exe"] {
            assert!(checked(bad).is_err(), "{bad}");
        }
    }
}
