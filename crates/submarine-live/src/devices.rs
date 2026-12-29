//! Device enumeration, Bluetooth hints, and PulseAudio source helpers.

use anyhow::Result;
use cpal::SampleFormat;
use cpal::SizedSample;
use cpal::traits::DeviceTrait;

pub(crate) fn probe_typed_stream<T: SizedSample>(
    device: &cpal::Device,
    input: bool,
    config: &cpal::StreamConfig,
) -> bool {
    let result = if input {
        device.build_input_stream(config, |_: &[T], _| {}, |_| {}, None)
    } else {
        device.build_output_stream(config, |_: &mut [T], _| {}, |_| {}, None)
    };
    result.is_ok()
}

/// Bluetooth HFP/HSP links carry microphone audio in narrowband (8 kHz) or
/// at best wideband (16 kHz) speech codecs, destroying the bandwidth that
/// voice isolation depends on. Detection is best-effort: exact cpal/ALSA
/// names, or the PulseAudio device.bus property when going through the
/// "pulse" wrapper device.
pub(crate) fn bluetooth_name_hint(name: &str) -> bool {
    let lowered = name.to_lowercase();
    // 'headset' is deliberately absent: wired USB headsets carry it in their
    // names just as often, and false warnings tell users to switch to the
    // wired microphone they already use.
    lowered.contains("bluez") || lowered.contains("bluetooth") || lowered.contains("airpods")
}

/// Checks the PulseAudio `device.bus` property of one source; `None` checks
/// the server default source. pactl prints property values quoted.
pub(crate) fn pactl_source_is_bluetooth(source: Option<&str>) -> bool {
    let run = |args: &[&str]| {
        std::process::Command::new("pactl")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    let name = match source {
        Some(name) => name.to_string(),
        None => {
            let Some(default) = run(&["get-default-source"]) else {
                return false;
            };
            let default = default.trim().to_string();
            if default.is_empty() {
                return false;
            }
            default
        }
    };
    let Some(listing) = run(&["list", "sources"]) else {
        return false;
    };
    listing.split("Source #").any(|block| {
        block.contains(&format!("Name: {name}"))
            && block.lines().any(|line| {
                line.trim_start().starts_with("device.bus") && line.contains("bluetooth")
            })
    })
}

/// Name of the PulseAudio server default source, when resolvable.
pub(crate) fn pactl_default_source_name() -> Option<String> {
    let output = std::process::Command::new("pactl")
        .args(["get-default-source"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

/// True when the PulseAudio server currently has a source with exactly this
/// name.
pub(crate) fn pactl_source_exists(name: &str) -> bool {
    let output = std::process::Command::new("pactl")
        .args(["list", "short", "sources"])
        .output()
        .ok()
        .filter(|o| o.status.success());
    output
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some(name))
        })
        .unwrap_or(false)
}

/// First real capture source: not Submarine's own virtual devices and not a
/// monitor port. Used to escape the feedback loop where the server default
/// has become Submarine's virtual microphone — capturing that would loop
/// processed silence back as input while the watchdog sees healthy callbacks.
pub(crate) fn pactl_first_real_source() -> Option<String> {
    let output = std::process::Command::new("pactl")
        .args(["list", "short", "sources"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .find(|name| !name.contains("clearvoice") && !name.ends_with(".monitor"))
        .map(str::to_string)
}

pub(crate) fn probe_stream_config(
    device: &cpal::Device,
    input: bool,
    config: &cpal::StreamConfig,
    format: SampleFormat,
) -> bool {
    match format {
        SampleFormat::F32 => probe_typed_stream::<f32>(device, input, config),
        SampleFormat::I16 => probe_typed_stream::<i16>(device, input, config),
        SampleFormat::U16 => probe_typed_stream::<u16>(device, input, config),
        _ => true,
    }
}

pub(crate) fn choose_config(
    device: &cpal::Device,
    input: bool,
    desired_rate: u32,
    buffer_ms: usize,
) -> Result<(cpal::StreamConfig, SampleFormat)> {
    let configs: Vec<_> = if input {
        device.supported_input_configs()?.collect()
    } else {
        device.supported_output_configs()?.collect()
    };
    let chosen = configs
        .into_iter()
        .filter(|config| {
            config.min_sample_rate().0 <= desired_rate && config.max_sample_rate().0 >= desired_rate
        })
        .min_by_key(|config| {
            (
                usize::from(config.channels() != 1),
                usize::from(config.sample_format() != SampleFormat::F32),
            )
        });
    let (chosen, supported_buffer) = if let Some(chosen) = chosen {
        let supported_buffer = *chosen.buffer_size();
        (
            chosen.with_sample_rate(cpal::SampleRate(desired_rate)),
            supported_buffer,
        )
    } else if input {
        (
            device.default_input_config()?,
            cpal::SupportedBufferSize::Unknown,
        )
    } else {
        (
            device.default_output_config()?,
            cpal::SupportedBufferSize::Unknown,
        )
    };
    let mut stream_config = chosen.config();
    if buffer_ms > 0 {
        let desired = (stream_config.sample_rate.0 as usize * buffer_ms / 1000).max(1) as u32;
        let frames = match supported_buffer {
            cpal::SupportedBufferSize::Range { min, max } => desired.clamp(min, max),
            cpal::SupportedBufferSize::Unknown => desired,
        };
        stream_config.buffer_size = cpal::BufferSize::Fixed(frames);
        if !probe_stream_config(device, input, &stream_config, chosen.sample_format()) {
            stream_config.buffer_size = cpal::BufferSize::Default;
        }
    }
    Ok((stream_config, chosen.sample_format()))
}
