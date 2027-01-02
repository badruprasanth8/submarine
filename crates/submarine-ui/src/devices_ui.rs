//! Device enumeration for the pickers.

/// The virtual microphone as cpal names it, when the engine has created it.
/// Linux names the PulseAudio remap-source with "clearvoice" in it; on
/// Windows the meeting-facing endpoint is the cable's capture side,
/// "CABLE Output" — the same device Zoom/Teams users are told to pick.
/// Matching only the Linux name here made the test-your-isolation panel
/// report "virtual microphone not found" on Windows forever.
pub(crate) fn virtual_mic_device_name() -> Option<String> {
    enumerate_input_devices().into_iter().find(|name| {
        if cfg!(target_os = "windows") {
            crate::driver_install::is_virtual_capture(name)
        } else {
            name.contains("clearvoice")
        }
    })
}

/// The most recent enumeration failure, surfaced in the UI instead of the
/// silent empty-picker fallback the Windows field report hit: users saw
/// "system default" and nothing else with no hint WHY. The picker being
/// empty is a symptom the user can report only if the reason is visible.
static LAST_ENUMERATION_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn last_enumeration_error() -> Option<String> {
    LAST_ENUMERATION_ERROR
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

fn note_enumeration_error(context: &str, error: &dyn std::fmt::Display) {
    if let Ok(mut guard) = LAST_ENUMERATION_ERROR.lock() {
        *guard = Some(format!("{context}: {error}"));
    }
}

pub(crate) fn enumerate_output_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let mut names = Vec::new();
    match host.output_devices() {
        Ok(devices) => {
            for device in devices {
                match device.name() {
                    Ok(name) => names.push(name),
                    Err(error) => note_enumeration_error("reading a device name failed", &error),
                }
            }
        }
        Err(error) => note_enumeration_error("output device enumeration failed", &error),
    }
    names
}

pub(crate) fn enumerate_input_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let mut names = Vec::new();
    match host.input_devices() {
        Ok(devices) => {
            for device in devices {
                match device.name() {
                    Ok(name) => names.push(name),
                    Err(error) => note_enumeration_error("reading a device name failed", &error),
                }
            }
        }
        Err(error) => note_enumeration_error("microphone enumeration failed", &error),
    }
    names
}

/// Selectable inputs as (display label, engine value) pairs. On Linux cpal
/// can only see "default"/"pulse" — not real microphones — so the picker
/// enumerates PulseAudio sources directly and the value is the source name
/// the engine routes through PULSE_SOURCE. Elsewhere cpal enumeration is
/// accurate and the value is the cpal device name.
pub(crate) fn enumerate_selectable_inputs() -> Vec<(String, String)> {
    if cfg!(target_os = "linux") {
        let output = std::process::Command::new("pactl")
            .args(["list", "sources"])
            .output()
            .ok()
            .filter(|o| o.status.success());
        let Some(output) = output else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut devices = Vec::new();
        for block in text.split("Source #").skip(1) {
            let name = block
                .lines()
                .find_map(|line| line.trim().strip_prefix("Name: "))
                .unwrap_or("")
                .trim()
                .to_string();
            // Monitor ports are outputs listening back, not microphones, and
            // Submarine's own virtual devices must never be selectable as
            // input — picking them loops processed silence back as capture.
            if name.is_empty() || name.ends_with(".monitor") || name.contains("clearvoice") {
                continue;
            }
            let description = block
                .lines()
                .find_map(|line| line.trim().strip_prefix("Description: "))
                .unwrap_or("")
                .trim()
                .to_string();
            let label = if description.is_empty() {
                name.clone()
            } else {
                description
            };
            devices.push((label, name));
        }
        devices
    } else {
        enumerate_input_devices()
            .into_iter()
            // The virtual cable's capture endpoint must never be a
            // selectable microphone: output routes into the same cable,
            // so picking it feeds processed audio back as input — a
            // feedback loop a user confirmed seeing in the picker.
            .filter(|name| !crate::driver_install::is_virtual_capture(name))
            .map(|name| (name.clone(), name))
            .collect()
    }
}
