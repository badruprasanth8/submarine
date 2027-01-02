// Input-space cosine separability: enrollment-reference vs scene sections.
use submarine_core::speaker_verify::SpeakerVerifier;
fn main() {
    let path = std::env::args().nth(1).expect("wav");
    let ort = std::env::var("ORT_DYLIB_PATH").unwrap_or_default();
    let env = submarine_core::speaker_verify::create_environment(std::path::Path::new(&ort))
        .expect("env");
    let mut v = SpeakerVerifier::load(
        &env,
        std::path::Path::new("models/speaker-verification/campplus.onnx"),
    )
    .expect("load");
    let audio = submarine_core::wav::read_wav(std::path::Path::new(&path)).expect("read");
    let win = 3 * 16000;
    let emb_at = |v: &mut SpeakerVerifier, t: f32| -> Vec<f32> {
        let s = (t * 16000.0) as usize;
        v.embedding(&audio[s..(s + win).min(audio.len())])
            .expect("emb")
    };
    let reference = emb_at(&mut v, 5.0);
    for t in [31.0, 34.0, 36.0, 55.0, 58.0, 39.0, 45.0, 8.0] {
        let e = emb_at(&mut v, t);
        let c = submarine_core::speaker_verify::cosine(&e, &reference);
        let zone = match t as usize {
            0..=29 => "target",
            30..=37 => "silence",
            38..=53 => "interferer",
            54..=60 => "silence2",
            _ => "target2",
        };
        println!("t={t:5.1} {zone:10} cosine={c:.3}");
    }
}
