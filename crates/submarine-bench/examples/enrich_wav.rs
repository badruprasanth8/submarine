//! Offline wav enrichment for listening experiments: reads a mono 16 kHz
//! wav, passes it through the exact enrichment chain the live engine applies
//! after extraction+postfilter, writes the result. Measurement tool for
//! voice-quality tuning — compose after denoise_wav to reproduce the full
//! meeting-heard output chain offline.
use std::path::Path;
use submarine_core::enrich::EnrichmentChain;
use submarine_core::wav::{read_wav, write_wav};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let input = args.get(1).map(String::as_str).unwrap_or("in.wav");
    let output = args.get(2).map(String::as_str).unwrap_or("out.wav");
    let mut samples = read_wav(Path::new(input))?;
    let mut chain = EnrichmentChain::new();
    // Match the streaming frame size the live worker renders with.
    for frame in samples.chunks_mut(256) {
        chain.process(frame);
    }
    write_wav(Path::new(output), &samples)?;
    println!("wrote {} samples to {}", samples.len(), output);
    Ok(())
}
