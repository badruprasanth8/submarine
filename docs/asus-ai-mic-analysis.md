# How the ASUS AI Noise-Canceling Mic works — and how Submarine differs

Sources: ASUS/ROG product documentation and press interviews with the ASUS
Audio Engineering Lab (2020-2022), plus Submarine's own head-to-head
measurements of the same technology class (docs/competitive-validation.md).

## What ASUS ships

ASUS AI noise cancellation exists in three forms:

1. **USB-C/3.5mm AI Noise Canceling Mic Adapter** — a dongle with a dedicated
   audio chipset running the model on-device, so any headset plugged into it
   gets noise reduction with zero software.
2. **ROG/ASUS headsets** — the same dedicated processor built in.
3. **Laptop software (MyASUS)** — the same class of processing running on the
   laptop's CPU at the driver level, presented as a virtual input device any
   app can use.

Marketing claims have inflated over the years — "10,000 types of noise"
(2019) became "over 50-million types" (2022) — but the architecture described
consistently by their engineers is stable: a machine-learning model trained
on a large database of recorded noises, optimized for real-time inference on
a small chip.

## The mechanism: speaker-agnostic speech-vs-noise classification

The core of the product is a neural network trained supervised on pairs of
(clean speech, noise recording). It learns one discrimination: **"does this
spectro-temporal content look like a human voice, or like noise?"**
Everything that looks like voice passes; everything else is suppressed.

This is exactly the same architecture class as NVIDIA Broadcast, Krisp,
RTX Voice, and the open-source DeepFilterNet/RNNoise family — deep noise
suppression (DNS). The differences between vendors are training data,
model size, tuning and integration, not the fundamental mechanism.

Engineering details inferable from their docs and the class:

- The model runs in real time on a small dedicated chip or a fraction of a
  CPU core — the networks are small (low millions of parameters or fewer),
  frame-by-frame spectral processing with recurrent temporal state.
- ASUS emphasizes "preserving vocal harmonics" — i.e. their loss/tuning
  weights naturalness of speech, which is why ASUS-class output sounds
  relatively clean compared to aggressive noise gates.
- Some products also offer "two-way" cancellation — the same denoiser
  applied to the incoming speaker audio, cleaning the other end of the call.

## What it measurably cannot do: remove other people's voices

Because the model only distinguishes speech-from-noise, **any** human voice
near the mic is "speech" — the system has no way to know which voice is
yours. There is no enrollment, no voiceprint, no speaker conditioning in the
architecture. The marketing implies otherwise ("removes background voices"),
but that claim does not survive contact with physics.

Measured (docs/competitive-validation.md — the exact technology class,
DeepFilterNet-3 standalone, identical loud-office fixtures):

- Colleagues talking nearby leak through as **intact, intelligible speech** —
  leak peaks around -26 dB with speech periodicity (harmonicity 0.64-0.65,
  essentially undamaged voice). You can understand what they say.
- The output voice itself is near-transparent when only noise is present
  (39.3 dB waveform fidelity on clean voice) — this is the genuine strength
  of the class, and why the products review well in noisy-but-single-talker
  environments.

## How Submarine's mechanism differs

Submarine's extraction model is **speaker-conditioned**: it builds an
embedding of *your* voice (explicit enrollment or silent auto-enrollment —
docs/auto-enrollment.md) and extracts only the speech that matches it.
Colleagues' voices are not "noise" to a denoiser, but they are "not you" to
a voiceprint extractor — they are suppressed as interferers, currently
-37.7 dB explicit-enrollment peak rejection in the competitive fixture, with
speech structure destroyed even when residue remains.

The measured tradeoffs today:

| axis | ASUS-class denoising | Submarine |
|---|---|---|
| stationary noise | strong | strong |
| colleagues' voices | **leak through intelligibly** | **suppressed, unintelligible residue** |
| voice naturalness (noise-only) | near-transparent | improving — 14-15 dB fidelity class after the v0.6.0 model swap, not yet transparent |
| setup friction | zero | zero since v0.5.0 (auto-enrollment) |
| two-way (speaker-side) cleanup | yes | not yet (#170) |
| hardware requirements | their chip or a modern CPU | CPU-only, no special hardware |

## Strategic conclusions

1. Their marketing never demonstrates the loud-multi-talker office for a
   structural reason — the architecture can't do it. Ours is the only
   mechanism in the category that can.
2. Their genuine strength — transparent naturalness in noise-only
   conditions — is the bar for Submarine's maturity work. The v0.6.0 model
   swap (VoxLock-SVD-7.49M) is the first big step; the fidelity gap is now
   an engineering problem with a measured trajectory, not a research
   unknown.
3. The dongle form factor is worth learning from: hardware-offloaded
   inference means zero CPU cost on the host. Submarine's browser extension
   and potential future NPU/GPU offload paths serve the same end.
