use submarine_core::speaker_verify::SpeakerVerifier;
fn main() {
    let wav_path = std::env::args().nth(1).expect("wav path");
    let start_s: f32 = std::env::args()
        .nth(2)
        .unwrap_or("0".into())
        .parse()
        .unwrap();
    let dur_s: f32 = std::env::args()
        .nth(3)
        .unwrap_or("2".into())
        .parse()
        .unwrap();
    let ort = std::env::var("ORT_DYLIB_PATH").unwrap_or_default();
    let env = submarine_core::speaker_verify::create_environment(std::path::Path::new(&ort))
        .expect("env");
    let mut v = SpeakerVerifier::load(
        &env,
        std::path::Path::new("models/speaker-verification/campplus.onnx"),
    )
    .expect("load");
    let audio = submarine_core::wav::read_wav(std::path::Path::new(&wav_path)).expect("read");
    let start = (start_s * 16000.0) as usize;
    let len = (dur_s * 16000.0) as usize;
    let slice = &audio[start..(start + len).min(audio.len())];
    let fb = submarine_core::speaker_verify::FbankExtractor::new().extract(slice);
    let frames = submarine_core::speaker_verify::FbankExtractor::n_frames(slice.len());
    println!("rust frames {frames}");
    print!("rust row0:");
    for x in fb.iter().take(8) {
        print!(" {:.3}", x);
    }
    println!();
    print!("rust row50:");
    for i in 0..8 {
        print!(" {:.3}", fb[50 * 80 + i]);
    }
    println!();
    let e = v.embedding(slice).expect("embed");
    print!("emb:");
    for x in e.iter() {
        print!(" {x:.5}");
    }
    println!();
}
