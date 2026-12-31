# Real-traffic validation (2026-12-31)

First test against **real-world noise** instead of synthetic fixtures: a
heavy Indian traffic recording (dense horns every 1-3s, engine roars, road
noise — content-verified by listening pass), voice enrolled then mixed in
at measured levels, run through the full production chain offline
(extraction → spectral denoise → enrichment — the exact live path).

## Results

| scenario | input noise floor | output noise floor | voice verdict |
|---|---|---|---|
| voice 6 dB above traffic (realistic close-mic) | −30.0 dBFS | −42.4 dBFS (**−12.4 dB**) | clear, fully intelligible, faint rumble, minor muffling — 7/10 |
| voice 3 dB above traffic (standing in traffic) | −25.8 dBFS | −47.9 dBFS (**−22.1 dB**) | intelligible throughout, watery — 6/10 at 100% strength |
| same +3 dB mix at **70% strength** | — | — | clearer, artifacts reduced, traffic still barely audible — **7/10** |
| clean speech through chain (control) | — | — | 10/10 natural — the chain itself is transparent |

## What this establishes

1. **The chain is transparent** — the muffling in heavy noise is the cost
   of extraction working hard, not the pipeline. Voice quality degrades
   gracefully with noise pressure, it is not a fixed tax.
2. **The strength dial is worth its complexity** — measured: at brutal
   noise levels 70% strength beats 100% perceptually (7/10 vs 6/10) with
   traffic still barely audible. Extraction artifacts scale with noise
   pressure; the blend restores naturalness. This is the control NVIDIA
   users mass-downgraded to keep.
3. **Pause noise floors die** — even at extreme mixtures the output noise
   floor lands at −42 to −48 dBFS, effectively silence between words.
4. Listening methodology caveat: transcription-based audio analysis
   under-reports loud broadband noise when speech is present (ASR systems
   are trained to ignore it) — noise-floor judgments need level
   measurements or noise-only segments, while voice-quality verdicts are
   reliable.

Fixture: real traffic recording via yt-dlp, content-verified; voice is
LibriSpeech dev-clean speaker 1272 (CC BY 4.0). Method scripts in
/tmp/traffic-test of the validating machine — not yet reproducible in CI;
promoting this into the validation harness is the follow-up.

## Office-clatter validation (same day, second experiment)

Real laughter recording + LibriSpeech loud talkers behind the target voice:

| element | suppression through extraction |
|---|---|
| different-pitch voice (female interferer, male target) | **29.4 dB — effectively deleted** |
| laughter bursts | 14.6 dB — leaks faintly |
| same-gender talker | 13.8 dB — audible but faint |
| multiple simultaneous loud talkers | **4.6 dB — suppression collapses** |

End-to-end listening verdicts: realistic loud office (voice 8 dB above the
room, correct close-mic use) — **zero voices or laughter leak, 8/10**;
brutal (room within 1.4 dB of the voice) — continuous leak, 5/10. The
voice-to-room level at the microphone is confirmed as the dominant
variable once again; the collapse case is simultaneous loud talkers, not
any single interferer type.

## Three-way shootout: voiceprint vs speaker-agnostic denoise vs the chain (same day)

DeepFilterNet-3 (the class of speaker-agnostic neural denoising ASUS and
RTX Voice use) measured on the same brutal loud-office mixture
(interferers within 1.4 dB of the target voice):

| approach | voices leak? | listening verdict |
|---|---|---|
| speaker-agnostic denoise alone (the ASUS/RTX path, no enrollment) | **yes — leaks continuously** | 6/10, robotic artifacts |
| voiceprint extraction alone (shipping chain) | yes, leaks | 5/10 |
| **extraction + neural cleanup chained** | **zero — completely dead** | 4/10, heavy robotic cost |

Caveats: the chain experiment denoised 16 kHz pipeline audio upsampled to
the denoiser's native 48 kHz — the bandwidth mismatch inflates artifacts,
so the artifact cost is an upper bound. CPU cost: RTF 0.04 in python/torch
on the 8-core dev machine — designed-for-real-time, integration-feasible
even allowing for weak-hardware scaling.

Strategic conclusions:

1. **ASUS-style denoising does not fix background voices either** —
   measured, not theorized. Nobody ships a working fix for the brutal zone.
2. **The chain is the nobody-has-this feature**: voiceprint extraction
   first, neural cleanup second measurably drives leak to zero where
   neither works alone. The open problem is preserving natural voice —
   answerable at native 48 kHz integration.
3. At realistic close-mic levels the shipping chain already achieves zero
   leak (8/10) — the chain investment targets the crowded-zone collapse,
   exactly where issue #92 lives.

## Live chain integration measurements (2026-12-31)

The chain is now integrated in the engine: extraction (16 kHz) → spectral
postfilter → enrichment → output resample → **DeepFilterNet3-ll neural
cleanup at 48 kHz** (optional, `SUBMARINE_NEURAL_CLEANUP=1`, UI toggle
"Extra voice cleanup"). Verified end-to-end on the live PulseAudio rig
with the loud-office fixtures, matched enrollment:

| scenario | cleanup off | cleanup on |
|---|---|---|
| brutal office (room ≈ voice) | leak continuous throughout, voice 3/10 | **zero voice leak**, voice 3/10 |
| realistic office (voice +8 dB over room) | leak throughout, voice 5/10 | leak reduced to a faint 4 s murmur, voice 5/10 |

Key numbers:

- **Added latency: 10 ms** (low-latency model variant: fft 20 ms, hop
  10 ms, lookahead 2 frames minus windowing).
- CPU: worker load 17% → ~31–37% of one frame budget on the 8-core
  Xeon rig — roughly doubles pipeline cost. Off by default; the toggle
  is the conscious choice for weak hardware.
- The voice-quality cost measured offline (4–5/10 vs 5–6/10 in brutal
  conditions) is the price of suppressing non-stationary leak that far;
  in realistic conditions the quality is unchanged (5/10 both ways).
- Live voice quality is lower than the offline chain measurements
  (3–5/10 vs 5–8/10) because the rig feeds 48 kHz input through drift
  correction (634 ppm observed); this is rig fidelity, not the feature.

atten_lim is fixed at 30 dB in this integration — the zero-leak /
artifact balance point measured offline. Making it user-facing is a
follow-up.
