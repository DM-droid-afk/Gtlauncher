//! Draw distance (`VICTORY_NEAR_ONLY=<scale>`): the title's own `lodScale`
//! held low while it runs, so the world is drawn only close by.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1, image offsets;
//! docs/title-patch-candidates.md, second pass, C): `ApplySystemSettingsToRenderer`
//! (+0x22434a0) copies the settings object's `lodScale` into the renderer's
//! global at +0xa15e200. Everything that scales LOD distances reads that
//! global, not the settings object, so writing it is enough and no byte of
//! the title's code changes. The value is written again when the title
//! applies its settings (a menu change, or the load-time apply), hence the
//! look every 250 ms.
//!
//! Only a value the title itself has put there is replaced: `lodScale` stays
//! in 0.05..=4 here, so another build's unused global (0, or something else)
//! is left alone. The build is also checked by the settings getter's bytes,
//! as `title_settings` does, before anything is written.
//!
//! This is a picture change, not a fix: what the title culls for streaming is
//! its own, and only what it draws is affected.

use std::time::Duration;

/// `lodScale`'s place in the renderer (`ApplySystemSettingsToRenderer`).
const LOD_SCALE: usize = 0xa15_e200;
/// How often the global is looked at; the title applies settings rarely.
const POLL: Duration = Duration::from_millis(250);

/// `VICTORY_NEAR_ONLY`: the scale asked for (0.05 to 1.0), or why not.
pub(crate) fn asked() -> Option<f32> {
    let spec = std::env::var("VICTORY_NEAR_ONLY").ok()?;
    match parse(&spec) {
        Some(scale) => Some(scale),
        None => {
            eprintln!("VIctory: VICTORY_NEAR_ONLY={spec}: expected 0.05 to 1.0 (1.0 is the title's own)");
            None
        }
    }
}

/// The scale in `spec`, `None` outside 0.05 to 1.0 or when it is not a number.
pub(crate) fn parse(spec: &str) -> Option<f32> {
    let scale: f32 = spec.trim().parse().ok()?;
    (scale.is_finite() && (0.05..=1.0).contains(&scale)).then_some(scale)
}

/// Starts holding the title's `lodScale` at what `VICTORY_NEAR_ONLY` asks for,
/// unless it is unset or malformed.
pub(crate) fn start(base: usize) {
    let Some(scale) = asked() else {
        return;
    };
    if base == 0 {
        return;
    }
    if !crate::title_settings::same_bytes(base + victory_loader::title_quality::TITLE.getter_at, victory_loader::title_quality::TITLE.getter_head) {
        tracing::info!("draw distance: not the title build expected, VICTORY_NEAR_ONLY left alone");
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("victory-near".into()).spawn(move || run(base, scale));
    });
}

fn run(base: usize, scale: f32) {
    let at = base + LOD_SCALE;
    tracing::info!(scale, "draw distance: VICTORY_NEAR_ONLY asked; waiting for the title's lodScale");
    let mut said = false;
    loop {
        std::thread::sleep(POLL);
        let Some(now) = read_f32(at) else { continue };
        // Before the title's own apply the global is 0 (or nothing yet): leave
        // it to the title. A scale outside the sane range is not lodScale on
        // this build, so it is left alone too.
        if !(0.05..=4.0).contains(&now) || now <= scale + 0.001 {
            continue;
        }
        if write_f32(at, scale) && !said {
            said = true;
            tracing::info!(was = now, now = scale, "draw distance: lodScale lowered");
        }
    }
}

fn read_f32(at: usize) -> Option<f32> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut value = [0u8; 4];
    // SAFETY: the kernel copies at most four bytes into `value`, and fails
    // where there is nothing to read.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), at as *const _, value.as_mut_ptr().cast(), value.len(), std::ptr::null_mut())
    };
    (ok != 0).then(|| f32::from_le_bytes(value))
}

fn write_f32(at: usize, value: f32) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let bytes = value.to_bits().to_le_bytes();
    // SAFETY: the value is four bytes of our own, written into the title's
    // process (this one); a failure changes nothing.
    unsafe {
        WriteProcessMemory(GetCurrentProcess(), at as *mut _, bytes.as_ptr().cast(), bytes.len(), std::ptr::null_mut()) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_are_parsed() {
        assert_eq!(parse("0.4"), Some(0.4));
        assert_eq!(parse(" 1 "), Some(1.0));
        assert_eq!(parse("0.05"), Some(0.05));
        assert_eq!(parse("0"), None);
        assert_eq!(parse("0.01"), None);
        assert_eq!(parse("1.5"), None);
        assert_eq!(parse("near"), None);
        assert_eq!(parse("NaN"), None);
    }
}
