// Offline VAD probability timeline for a 16kHz wav — validates the
// interference-evidence input signal against ground-truth scene sections.
fn main() {
    let path = std::env::args().nth(1).expect("wav path");
    let samples = submarine_core::wav::read_wav(std::path::Path::new(&path)).expect("read");
    let rate = 16000u32;
    let mut vad = submarine_core::InputVad::new(rate);
    let chunk = rate as usize / 2;
    for (i, c) in samples.chunks(chunk).enumerate() {
        vad.feed(c);
        println!(
            "t={:.1} prob500={:.3} prob100={:.3}",
            i as f32 * 0.5,
            vad.speech_probability(500),
            vad.speech_probability(100)
        );
    }
}
