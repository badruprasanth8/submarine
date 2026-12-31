//! Offline DeepFilterNet measurement harness: reads a mono 16 kHz wav,
//! resamples to the model's native 48 kHz, enhances through the official
//! libDF streaming pipeline (DeepFilterNet3 low-latency, MIT/Apache), and
//! writes the result at 16 kHz. Measures wall-clock RTF on this machine.
//!
//! Args: <in.wav> <out.wav> [atten_lim_db] [post_filter_beta]
//! atten_lim_db mixes enhanced with noisy: lower values = more natural
//! voice, less noise suppression — the artifact-control dial.

use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::Array2;
use std::path::Path;
use std::time::Instant;
use submarine_core::wav::{read_wav, write_wav};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let input = args.get(1).map(String::as_str).unwrap_or("in.wav");
    let output = args.get(2).map(String::as_str).unwrap_or("out.wav");
    let atten: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(100.0);
    let pf_beta: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0);

    let samples16k = read_wav(Path::new(input))?;

    // 16k→48k linear upsample (source band-limited to 8k; fine for measurement).
    let mut samples48k = Vec::with_capacity(samples16k.len() * 3);
    for w in samples16k.windows(2) {
        for k in 0..3 {
            samples48k.push(w[0] + (w[1] - w[0]) * k as f32 / 3.0);
        }
    }
    if let Some(&last) = samples16k.last() {
        samples48k.push(last);
    }

    let df_params = DfParams::default();
    let r_params = {
        let p = RuntimeParams::default_with_ch(1).with_atten_lim(atten);
        if pf_beta > 0.0 {
            p.with_post_filter(pf_beta)
        } else {
            p
        }
    };
    let mut model = DfTract::new(df_params, &r_params)?;
    let hop = model.hop_size;
    let sr = model.sr;
    println!("df model sr={sr} hop={hop} fft={}", model.fft_size);

    let n_frames = samples48k.len() / hop;
    let mut enh = vec![0f32; n_frames * hop];
    let t0 = Instant::now();
    for i in 0..n_frames {
        let frame: Array2<f32> =
            Array2::from_shape_vec((1, hop), samples48k[i * hop..(i + 1) * hop].to_vec())?;
        let mut out_frame = Array2::<f32>::zeros((1, hop));
        model.process(frame.view(), out_frame.view_mut())?;
        for (dst, src) in enh[i * hop..(i + 1) * hop].iter_mut().zip(out_frame.iter()) {
            *dst = *src;
        }
    }
    let elapsed = t0.elapsed().as_secs_f32();
    let audio_s = samples48k.len() as f32 / sr as f32;
    println!(
        "enhanced {:.1}s in {:.2}s — RTF {:.3}",
        audio_s,
        elapsed,
        elapsed / audio_s
    );

    // back to 16k by decimation for comparison with the rest of the chain
    let out16k: Vec<f32> = enh.iter().step_by(3).copied().collect();
    write_wav(Path::new(output), &out16k)?;
    println!("wrote {} samples to {}", out16k.len(), output);
    Ok(())
}
