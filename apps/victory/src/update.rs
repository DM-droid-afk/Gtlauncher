//! Checking GitHub releases for a newer gtlauncher.exe and installing it.
//!
//! The launcher checks https://api.github.com/repos/DM-droid-afk/Gtlauncher/releases/latest,
//! parses the release (tag name, HTML page and the `gtlauncher.exe` asset), compares the
//! tag with CARGO_PKG_VERSION, and if newer downloads that asset.
//!
//! Because a running Windows executable cannot overwrite itself, the new exe is saved
//! next to the running one with a `.new` suffix and a small PowerShell helper (spawned
//! before the current process exits) performs the replacement after the current process
//! has ended, then restarts the new gtlauncher.exe. The paths reach the helper through
//! environment variables, so no path is ever embedded in executable script text.

use anyhow::{Context, Result};
use serde_json::Value;
use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GITHUB_API: &str = "https://api.github.com/repos/DM-droid-afk/Gtlauncher/releases/latest";
const GITHUB_RELEASES: &str = "https://github.com/DM-droid-afk/Gtlauncher/releases";
const EXE_NAME: &str = "gtlauncher.exe";
const MIN_EXE_BYTES: u64 = 1024;
/// A release exe is tens of MiB; this only stops a hostile or broken response from
/// filling memory. The real limit is enforced while reading.
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const UPDATE_HELPER_SETTLE_SECS: u64 = 2;
const UPDATE_HELPER_MOVE_TRIES: u32 = 30;
const UPDATE_HELPER_MAX_WAIT_MINUTES: u32 = 5;

/// The information found about a newer release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub asset_url: String,
    pub html_url: String,
}

impl ReleaseInfo {
    /// The version without the usual `v` prefix, for display.
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches(['v', 'V']).trim()
    }
}

/// Check the GitHub API for the latest release and compare it with this build.
///
/// A repository with no releases yet answers 404; that is "nothing to install",
/// not a failure.
pub fn check_for_update() -> Result<Option<ReleaseInfo>> {
    let request = ureq::get(GITHUB_API)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("gtlauncher/{}", env!("CARGO_PKG_VERSION")))
        .timeout(API_TIMEOUT);
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(error) => return Err(http_error(error)),
    };
    let body = response.into_string().context("could not read the GitHub release")?;
    release_from_json(&body)
}

fn http_error(error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(403, _) => {
            anyhow::anyhow!("GitHub refused the update check (HTTP 403; the API is likely rate limited)")
        }
        ureq::Error::Status(code, _) => anyhow::anyhow!("GitHub releases API returned HTTP {code}"),
        ureq::Error::Transport(error) => anyhow::anyhow!("could not reach the GitHub releases API: {error}"),
    }
}

/// Parse a `GET /releases/latest` body and decide whether it is newer than this build.
fn release_from_json(body: &str) -> Result<Option<ReleaseInfo>> {
    let release: Value = serde_json::from_str(body).context("GitHub returned an unreadable release")?;
    let tag_name = release
        .get("tag_name")
        .and_then(Value::as_str)
        .context("the latest release has no tag_name")?
        .trim()
        .to_owned();
    anyhow::ensure!(!tag_name.is_empty(), "the latest release has an empty tag_name");
    if !version_gt(&tag_name, env!("CARGO_PKG_VERSION"))? {
        return Ok(None);
    }
    let asset = release.get("assets").and_then(Value::as_array).and_then(|assets| {
        assets
            .iter()
            .find(|asset| asset.get("name").and_then(Value::as_str) == Some(EXE_NAME))
    });
    let asset_url = asset
        .and_then(|asset| asset.get("browser_download_url"))
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{GITHUB_RELEASES}/download/{tag_name}/{EXE_NAME}"));
    let html_url = release
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{GITHUB_RELEASES}/tag/{tag_name}"));
    Ok(Some(ReleaseInfo { tag_name, asset_url, html_url }))
}

/// Download the release exe beside the current executable as `<exe>.new`.
pub fn download_update(info: &ReleaseInfo) -> Result<PathBuf> {
    let current_exe = std::env::current_exe().context("could not find this program's path")?;
    let dest = staged_path(&current_exe).context("could not name the staged update")?;
    let response = ureq::get(&info.asset_url)
        .set("User-Agent", &format!("gtlauncher/{}", env!("CARGO_PKG_VERSION")))
        .timeout(DOWNLOAD_TIMEOUT)
        .call()
        .with_context(|| format!("could not download the update from {}", info.asset_url))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_UPDATE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read the update from {}", info.asset_url))?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_UPDATE_BYTES,
        "the downloaded update is larger than {} MiB",
        MAX_UPDATE_BYTES / (1024 * 1024)
    );
    validate_exe(&bytes)?;
    fs::write(&dest, &bytes).with_context(|| format!("could not write {}", dest.display()))?;
    Ok(dest)
}

/// Where a download for `current_exe` is staged before the helper swaps it in.
fn staged_path(current_exe: &Path) -> Option<PathBuf> {
    let dir = current_exe.parent()?;
    let mut name = current_exe.file_name()?.to_os_string();
    name.push(".new");
    Some(dir.join(name))
}

/// A Windows executable: at least a DOS header with a PE signature where it points.
fn validate_exe(bytes: &[u8]) -> Result<()> {
    anyhow::ensure!(
        bytes.len() as u64 >= MIN_EXE_BYTES,
        "the downloaded update is too small to be {EXE_NAME}"
    );
    anyhow::ensure!(bytes.starts_with(b"MZ"), "the downloaded update is not a Windows executable");
    let lfanew = u32::from_le_bytes(bytes[0x3c..0x40].try_into().expect("four bytes"));
    let lfanew = usize::try_from(lfanew).context("the downloaded update has a broken PE header")?;
    anyhow::ensure!(
        lfanew.checked_add(4).is_some_and(|end| end <= bytes.len()),
        "the downloaded update has a broken PE header"
    );
    anyhow::ensure!(
        &bytes[lfanew..lfanew + 4] == b"PE\0\0",
        "the downloaded update has no PE signature"
    );
    Ok(())
}

/// Trigger self-update: download the new exe and arrange for it to replace
/// the running one after this process exits, then restart it.
pub fn apply_update(info: &ReleaseInfo) -> Result<()> {
    let new_exe = download_update(info)?;
    let current_exe = std::env::current_exe().context("no current executable path")?;
    let script = helper_script(std::process::id());
    let mut helper = std::process::Command::new("powershell.exe");
    helper
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .env("GTLAUNCHER_UPDATE_NEW", &new_exe)
        .env("GTLAUNCHER_UPDATE_CUR", &current_exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // No console window of the helper flashes while the launcher is still up.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        helper.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    helper.spawn().with_context(|| "could not spawn the update helper")?;
    Ok(())
}

/// The hidden PowerShell helper: wait for `pid` to exit, swap the staged exe in
/// (retrying while antivirus or the shell still holds it), then restart it.
fn helper_script(pid: u32) -> String {
    format!(
        r#"$ErrorActionPreference = 'Stop'
$gtPid = {pid}
$deadline = (Get-Date).AddMinutes({max_wait})
while ((Get-Process -Id $gtPid -ErrorAction SilentlyContinue) -and ((Get-Date) -lt $deadline)) {{
    Start-Sleep -Milliseconds 500
}}
Start-Sleep -Seconds {settle}
$new = $env:GTLAUNCHER_UPDATE_NEW
$cur = $env:GTLAUNCHER_UPDATE_CUR
$dir = Split-Path -Parent $cur
$log = Join-Path $dir 'gtlauncher-update.log'
$moved = $false
$last = ''
for ($i = 0; $i -lt {tries}; $i++) {{
    try {{
        Move-Item -LiteralPath $new -Destination $cur -Force -ErrorAction Stop
        $moved = $true
        break
    }} catch {{
        $last = $_.Exception.Message
        Start-Sleep -Seconds 1
    }}
}}
if ($moved) {{
    Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
    try {{
        Start-Process -FilePath $cur -WorkingDirectory $dir
    }} catch {{
        "gtlauncher update: installed $cur but could not restart it: $($_.Exception.Message)" | Out-File -FilePath $log -Append -Encoding utf8
    }}
}} else {{
    "gtlauncher update: could not replace $cur with $new. Last error: $last" | Out-File -FilePath $log -Append -Encoding utf8
}}
"#,
        pid = pid,
        max_wait = UPDATE_HELPER_MAX_WAIT_MINUTES,
        settle = UPDATE_HELPER_SETTLE_SECS,
        tries = UPDATE_HELPER_MOVE_TRIES,
    )
}

/// Whether `a` is strictly newer than `b` under semantic-version rules
/// (prereleases sort below their release; build metadata is ignored).
fn version_gt(a: &str, b: &str) -> Result<bool> {
    Ok(Version::parse(a)?.cmp(&Version::parse(b)?) == Ordering::Greater)
}

#[derive(Debug, PartialEq, Eq)]
struct Version {
    numbers: Vec<u64>,
    prerelease: Vec<String>,
}

impl Version {
    fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        anyhow::ensure!(!text.is_empty(), "empty version");
        let text = text.split_once('+').map_or(text, |(core, _build)| core);
        let (core, prerelease) = text.split_once('-').map_or((text, ""), |(core, pre)| (core, pre));
        let numbers = core
            .split('.')
            .map(|part| {
                part.parse::<u64>()
                    .with_context(|| format!("invalid version component {part:?} in {text:?}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let prerelease = if prerelease.is_empty() {
            Vec::new()
        } else {
            prerelease.split('.').map(ToOwned::to_owned).collect()
        };
        Ok(Self { numbers, prerelease })
    }

    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.numbers.len().max(other.numbers.len());
        for i in 0..len {
            let a = self.numbers.get(i).copied().unwrap_or(0);
            let b = other.numbers.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                ord => return ord,
            }
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            // A release is newer than any prerelease of the same version.
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(&other.prerelease) {
                    match compare_prerelease(a, b) {
                        Ordering::Equal => {}
                        ord => return ord,
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        // Numeric identifiers sort below alphanumeric ones.
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

/// Entry point from the CLI: check for an update, and optionally install it.
pub fn run(check: bool, install: bool) -> Result<()> {
    match check_for_update()? {
        Some(info) => {
            println!(
                "New gtlauncher {} is available (you have v{}).",
                info.version(),
                env!("CARGO_PKG_VERSION")
            );
            println!("Release: {}", info.html_url);
            if install {
                apply_update(&info)?;
                println!("Update downloaded next to gtlauncher.exe.");
                println!("It replaces gtlauncher.exe and restarts it when this process exits.");
            } else {
                println!("Run `gtlauncher update --install` to download and install it.");
            }
        }
        None => {
            if check || !install {
                println!("gtlauncher is up to date (v{}).", env!("CARGO_PKG_VERSION"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> String {
        format!(
            r#"{{
                "html_url": "https://github.com/DM-droid-afk/Gtlauncher/releases/tag/{tag}",
                "tag_name": "{tag}",
                "assets": [
                    {{
                        "name": "notes.txt",
                        "browser_download_url": "https://github.com/DM-droid-afk/Gtlauncher/releases/download/{tag}/notes.txt"
                    }},
                    {{
                        "name": "gtlauncher.exe",
                        "browser_download_url": "https://github.com/DM-droid-afk/Gtlauncher/releases/download/{tag}/gtlauncher.exe"
                    }}
                ]
            }}"#
        )
    }

    /// A minimal byte image with a DOS header and a PE signature at `lfanew`.
    fn fake_exe(size: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; size];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes
    }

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
    fn version_comparison_understands_tags_and_prereleases() {
        assert!(version_gt("v2.0.0", "1.9.9").unwrap());
        assert!(version_gt("0.1.1-beta", "0.1.0").unwrap());
        assert!(!version_gt("0.1.0-beta", "0.1.0").unwrap());
        assert!(version_gt("0.1.0", "0.1.0-beta").unwrap());
        assert!(version_gt("0.1.0-beta.2", "0.1.0-beta.1").unwrap());
        assert!(!version_gt("0.1.0-alpha", "0.1.0-beta").unwrap());
        assert!(!version_gt("0.1.0-1", "0.1.0-alpha").unwrap());
        assert!(version_gt("0.1.0-alpha", "0.1.0-1").unwrap());
        assert!(version_gt("0.1.0-alpha.10", "0.1.0-alpha.9").unwrap());
        // Build metadata does not take part in the order.
        assert!(!version_gt("1.0.0+build.5", "1.0.0").unwrap());
        assert!(!version_gt("v0.1.0", "0.1.0").unwrap());
    }

    #[test]
    fn version_errors_are_reported() {
        assert!(version_gt("nightly", "1.0.0").is_err());
        assert!(version_gt("1.0.0", "1.0.").is_err());
        assert!(version_gt("", "1.0.0").is_err());
    }

    #[test]
    fn reads_a_newer_release() {
        let info = release_from_json(&release("v9.9.9")).unwrap().unwrap();
        assert_eq!(info.tag_name, "v9.9.9");
        assert_eq!(info.version(), "9.9.9");
        assert_eq!(
            info.asset_url,
            "https://github.com/DM-droid-afk/Gtlauncher/releases/download/v9.9.9/gtlauncher.exe"
        );
        assert_eq!(info.html_url, "https://github.com/DM-droid-afk/Gtlauncher/releases/tag/v9.9.9");
    }

    #[test]
    fn older_or_equal_releases_are_not_updates() {
        assert!(release_from_json(&release("v0.0.1")).unwrap().is_none());
        assert!(release_from_json(&release("v0.1.0")).unwrap().is_none());
        assert!(release_from_json(&release("0.1.0-beta")).unwrap().is_none());
    }

    #[test]
    fn a_release_without_the_asset_uses_the_direct_url() {
        let body = r#"{"tag_name":"v9.9.9","assets":[{"name":"notes.txt","browser_download_url":"https://example.com/notes.txt"}]}"#;
        let info = release_from_json(body).unwrap().unwrap();
        assert_eq!(
            info.asset_url,
            "https://github.com/DM-droid-afk/Gtlauncher/releases/download/v9.9.9/gtlauncher.exe"
        );
        assert_eq!(info.html_url, "https://github.com/DM-droid-afk/Gtlauncher/releases/tag/v9.9.9");
    }

    #[test]
    fn broken_releases_are_rejected() {
        assert!(release_from_json("not json").is_err());
        assert!(release_from_json("{}").is_err());
        assert!(release_from_json(r#"{"tag_name":"","assets":[]}"#).is_err());
        assert!(release_from_json(&release("nightly")).is_err());
    }

    #[test]
    fn the_staged_name_sits_beside_the_running_exe() {
        assert_eq!(
            staged_path(Path::new("gtlauncher.exe")),
            Some(PathBuf::from("gtlauncher.exe.new"))
        );
        assert_eq!(
            staged_path(Path::new("bin/gtlauncher.exe")),
            Some(PathBuf::from("bin/gtlauncher.exe.new"))
        );
        assert_eq!(staged_path(Path::new("")), None);
    }

    #[test]
    fn accepts_a_windows_executable() {
        assert!(validate_exe(&fake_exe(2048)).is_ok());
    }

    #[test]
    fn rejects_files_that_are_not_windows_executables() {
        assert!(validate_exe(b"not an exe").is_err());
        assert!(validate_exe(&[0u8; 2048]).is_err());
        assert!(validate_exe(&fake_exe(1000)).is_err());

        let mut no_dos = fake_exe(2048);
        no_dos[0] = b'X';
        assert!(validate_exe(&no_dos).is_err());

        let mut no_pe = fake_exe(2048);
        no_pe[0x80] = b'X';
        assert!(validate_exe(&no_pe).is_err());

        let mut past_the_end = fake_exe(2048);
        past_the_end[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(validate_exe(&past_the_end).is_err());
    }

    #[test]
    fn the_helper_waits_for_this_process() {
        let script = helper_script(4242);
        assert!(script.contains("$gtPid = 4242"));
        assert!(script.contains("Move-Item -LiteralPath $new -Destination $cur -Force"));
        assert!(script.contains("Start-Process -FilePath $cur -WorkingDirectory $dir"));
        assert!(script.contains("$env:GTLAUNCHER_UPDATE_NEW"));
        assert!(script.contains("$env:GTLAUNCHER_UPDATE_CUR"));
    }
}
