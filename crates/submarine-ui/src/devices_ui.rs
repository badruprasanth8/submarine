//! Device enumeration for the pickers.

use cpal::traits::{DeviceTrait, HostTrait};
/// The virtual microphone as cpal names it, when the engine has created it.
/// Linux names the PulseAudio remap-source with "clearvoice" in it; on
/// Windows the meeting-facing endpoint is the cable's capture side,
/// "CABLE Output" — the same device Zoom/Teams users are told to pick.
/// Matching only the Linux name here made the test-your-isolation panel
/// report "virtual microphone not found" on Windows forever.
pub(crate) fn virtual_mic_device_name() -> Option<String> {
    let fragment = if cfg!(target_os = "windows") {
        "CABLE Output"
    } else {
        "clearvoice"
    };
    enumerate_input_devices()
        .into_iter()
        .find(|name| name.contains(fragment))
}

pub(crate) fn enumerate_output_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for device in devices {
            if let Ok(name) = device.name() {
                names.push(name);
            }
        }
    }
    names
}

pub(crate) fn enumerate_input_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            if let Ok(name) = device.name() {
                names.push(name);
            }
        }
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
            .map(|name| (name.clone(), name))
            .collect()
    }
}
