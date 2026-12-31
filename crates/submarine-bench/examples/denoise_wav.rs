//! Offline wav denoiser for measurement experiments: reads a mono 16 kHz
//! wav, passes it through the spectral noise suppressor, writes the result.
//! Not a product feature — the measurement tool for the enroll-in-noise
//! experiment tracked in issue #92.
use std::path::Path;
use submarine_core::denoise::SpectralNoiseSuppressor;
use submarine_core::wav::{read_wav, write_wav};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let input = args.get(1).map(String::as_str).unwrap_or("in.wav");
    let output = args.get(2).map(String::as_str).unwrap_or("out.wav");
    let samples = read_wav(Path::new(input))?;
    let alpha: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6.0);
    let floor: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.1);
    let mut suppressor = SpectralNoiseSuppressor::tuned(16_000, alpha, floor);
    let mut cleaned = Vec::new();
    // Match the streaming frame size the live pipeline uses so the noise
    // estimate converges the same way it would in production.
    for frame in samples.chunks(256) {
        suppressor.process(frame, &mut cleaned);
    }
    write_wav(Path::new(output), &cleaned)?;
    println!("wrote {} samples to {}", cleaned.len(), output);
    Ok(())
}
