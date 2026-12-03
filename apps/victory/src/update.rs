//! Checking GitHub releases for a newer gtlauncher.exe and installing it.
//!
//! The launcher checks https://api.github.com/repos/DM-droid-afk/Gtlauncher/releases/latest,
//! parses the tag name, compares it with CARGO_PKG_VERSION, and if newer downloads the
//! gtlauncher.exe asset from the release download URL.
//!
//! Because a running Windows executable cannot overwrite itself, the new exe is saved
//! next to the running one with a `.new` suffix and a small PowerShell helper (spawned
//! before the current process exits) performs the replacement after the current process
//! has ended, then restarts the new gtlauncher.exe.

use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

const GITHUB_API: &str = "https://api.github.com/repos/DM-droid-afk/Gtlauncher/releases/latest";
const EXE_NAME: &str = "gtlauncher.exe";
const UPDATE_HELPER_WAIT_SECS: u64 = 2;

/// The information found about a newer release.
#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub asset_url: String,
    pub asset_name: String,
}

/// Check the GitHub API for the latest release and compare with the current version.
pub fn check_for_update() -> Result<Option<ReleaseInfo>> {
    let current = env!("CARGO_PKG_VERSION");
    let resp = ureq::get(GITHUB_API)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "gtlauncher")
        .call()
        .with_context(|| format!("could not reach GitHub releases API ({GITHUB_API})"))?;
    let status = resp.status();
    if !(200..300).contains(&status) {
        anyhow::bail!("GitHub releases API returned HTTP {status}");
    }
    let body = resp.into_string().context("could not read GitHub releases response")?;
    let tag_name = extract_tag_name(&body).context("release has no tag_name")?;
    let tag_version = tag_name.trim_start_matches('v');
    // Simple semver comparison: major.minor.patch
    let newer = version_gt(tag_version, current)?;
    if !newer {
        return Ok(None);
    }
    let asset_url = format!(
        "https://github.com/DM-droid-afk/Gtlauncher/releases/download/{tag_name}/{EXE_NAME}"
    );
    Ok(Some(ReleaseInfo {
        tag_name,
        asset_url,
        asset_name: EXE_NAME.to_owned(),
    }))
}

/// Download the new gtlauncher.exe next to the current executable as `<exe>.new`.
pub fn download_update(info: &ReleaseInfo) -> Result<PathBuf> {
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let dest = here.join(format!("{EXE_NAME}.new"));
    let mut resp = ureq::get(&info.asset_url)
        .set("User-Agent", "gtlauncher")
        .call()
        .with_context(|| format!("could not download update from {}", info.asset_url))?;
    let mut file = fs::File::create(&dest).with_context(|| format!("could not create {dest:?}"))?;
    std::io::copy(&mut resp.into_reader(), &mut file)
        .with_context(|| format!("failed writing {dest:?}"))?;
    Ok(dest)
}

/// Trigger self-update: download the new exe and arrange for it to replace
/// the running one after this process exits, then restart it.
pub fn apply_update(info: &ReleaseInfo) -> Result<()> {
    let new_exe = download_update(info)?;
    let current_exe = std::env::current_exe().context("no current executable path")?;
    // Spawn a PowerShell helper that waits for this process to exit, then moves
    // gtlauncher.exe.new over gtlauncher.exe and starts the new one.
    let script = format!(
        r#"while ($true) {{
            $p = Get-Process -Id {pid} -ErrorAction SilentlyContinue;
            if (-not $p) {{ break }}
            Start-Sleep -Seconds 1
        }}
        Start-Sleep -Seconds {wait};
        Move-Item -Force -Path '{new}' -Destination '{cur}';
        Start-Process -FilePath '{cur}'"#,
        pid = std::process::id(),
        wait = UPDATE_HELPER_WAIT_SECS,
        new = new_exe.display(),
        cur = current_exe.display(),
    );
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .spawn()
        .with_context(|| "could not spawn update helper")?;
    Ok(())
}

/// Whether `a` (major.minor.patch) is strictly greater than `b`.
fn version_gt(a: &str, b: &str) -> Result<bool> {
    let parse = |v: &str| -> Result<Vec<u32>> {
        v.split('.')
            .map(|p| p.parse::<u32>().with_context(|| format!("invalid version component {p:?}")))
            .collect()
    };
    let va = parse(a)?;
    let vb = parse(b)?;
    let n = va.len().max(vb.len());
    for i in 0..n {
        let x = va.get(i).copied().unwrap_or(0);
        let y = vb.get(i).copied().unwrap_or(0);
        if x > y {
            return Ok(true);
        }
        if x < y {
            return Ok(false);
        }
    }
    Ok(false)
}

/// Extracts the `"tag_name": "..."` value from a GitHub API JSON response body.
fn extract_tag_name(body: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let mut pos = 0;
    while let Some(at) = body[pos..].find(key) {
        let start = pos + at + key.len();
        let rest = &body[start..];
        let colon = rest.find(':')?;
        let after_colon = &rest[colon + 1..];
        let quote_start = after_colon.find('"')?;
        let value_start = quote_start + 1;
        let value_end = after_colon[value_start..].find('"')?;
        return Some(after_colon[value_start..value_start + value_end].to_owned());
    }
    None
}

/// Entry point from the CLI: check for an update, and optionally install it.
pub fn run(check: bool, install: bool) -> Result<()> {
    match check_for_update() {
        Ok(None) => {
            println!("gtlauncher is up to date (v{})", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Ok(Some(info)) => {
            println!(
                "New gtlauncher v{} is available (you have v{})",
                info.tag_name,
                env!("CARGO_PKG_VERSION")
            );
            if install {
                apply_update(&info)?;
                println!("Update downloaded to gtlauncher.exe.new next to gtlauncher.exe.");
                println!("It will replace gtlauncher.exe and restart when this process exits.");
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(version_gt("0.1.1", "0.1.0").unwrap());
        assert!(version_gt("1.0.0", "0.9.9").unwrap());
        assert!(!version_gt("0.1.0", "0.1.1").unwrap());
        assert!(!version_gt("0.1.0", "0.1.0").unwrap());
        assert!(version_gt("0.2.0", "0.1.9").unwrap());
        assert!(!version_gt("0.1.0", "0.2.0").unwrap());
        // Different segment counts: pad with zeros.
        assert!(version_gt("1.1", "1.0.9").unwrap());
        assert!(!version_gt("1.0", "1.0.1").unwrap());
    }

    #[test]
    fn extracts_tag_name_from_json() {
        let json = r#"{"tag_name":"v0.1.1","name":"Release 0.1.1","assets":[{"name":"gtlauncher.exe","browser_download_url":"https://github.com/DM-droid-afk/Gtlauncher/releases/download/v0.1.1/gtlauncher.exe"}]}"#;
        assert_eq!(extract_tag_name(json).as_deref(), Some("v0.1.1"));
    }

    #[test]
    fn extracts_tag_name_with_spaces() {
        let json = r#"{ "tag_name": "v0.2.0-beta" }"#;
        assert_eq!(extract_tag_name(json).as_deref(), Some("v0.2.0-beta"));
    }
}
