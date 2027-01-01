# Third-party notices

This repository is proposed under Apache-2.0. Third-party components and evaluation assets retain their own licenses.

## VoxLock and distilled variants

The voice-extraction model weights are downloaded by `scripts/download-models.sh` from [Hansda/VoxLock-SVD-7.49M](https://huggingface.co/Hansda/VoxLock-SVD-7.49M) (Apache-2.0), a distilled student of [arbazsiddiqui/voxlock](https://huggingface.co/arbazsiddiqui/voxlock). The browser extension separately uses weights from [YamiSukkehirho/voxlock-distill](https://huggingface.co/YamiSukkehirho/voxlock-distill) (Apache-2.0).

Upstream notice:

```text
VoxLock
Copyright 2026 Arbaz Siddiqui

The VoxLock model weights are fine-tuned from the REAL-TSE tfmap_context_causal_100 baseline checkpoint, trained by
Ke Zhang and released through the REAL-TSE WeSep project (https://github.com/REAL-TSE/wesep-real-tse). Ke Zhang has
confirmed that the inference code he wrote and the parameters he trained are available under Apache-2.0. This
notice is attribution only and does not imply endorsement by the REAL-TSE organizers.

wesep/ is the WeSep model code from the REAL-TSE challenge baseline (https://github.com/REAL-TSE/wesep-real-tse),
Apache-2.0 per its source headers, used unchanged.

demo/ort/ is ONNX Runtime Web 1.20.1 (https://github.com/microsoft/onnxruntime), MIT License, Copyright Microsoft.

Demo recordings: Krisp Voice Isolation Benchmark (CC BY-NC 4.0, Krisp) and the AMI Meeting Corpus (CC BY 4.0).
Second talker in the demo: LibriSpeech test-clean (CC BY 4.0), room-simulated.
```

Important restriction: the Krisp Voice Isolation Benchmark is CC BY-NC 4.0. Do not redistribute it in commercial or proprietary product artifacts. Use it only where its license permits the intended evaluation.

## ONNX Runtime

ONNX Runtime is MIT licensed, Copyright Microsoft. The benchmark dynamically loads a user-provided ONNX Runtime shared library; the binary is not committed to this repository.

## Rust dependencies

`rubato` is used for high-quality streaming sample-rate conversion and is dual-licensed MIT OR Apache-2.0, copyright Henrik Enquist and contributors.

Rust crate licenses are checked by `scripts/check-licenses.py` in Linux CI. The current dependency tree uses permissive licenses or license alternatives that permit permissive use; any new or unreviewed license expression fails the check until a human audits it. `Cargo.lock` is committed to make this audit reproducible.

## DeepFilterNet

The optional neural cleanup stage uses DeepFilterNet (https://github.com/Rikorose/DeepFilterNet),
MIT OR Apache-2.0 licensed, Copyright Hendrik Schroeter, Rikorose and contributors — specifically
its official Rust runtime (libdf) with the bundled DeepFilterNet3 low-latency model, consumed as a
git dependency without modification. The runtime's inference backend is tract
(https://github.com/sonos/tract), MIT OR Apache-2.0, Copyright Sonos and contributors.

## Hush AI boundary

Hush AI is not a dependency of this repository. It may be studied as a technical reference, but substantial Hush AI code must not be copied into Submarine. Any future exception requires explicit review and license attribution.

## Validation reference audio

`validation-audio/reference/librispeech_6930-75918-0000.wav` and
`validation-audio/reference/librispeech_6930-75918-0001.wav` are excerpts
of the LibriSpeech ASR corpus (test-clean split), licensed CC BY 4.0
(https://www.openslr.org/12). Attribution: LibriSpeech ASR corpus,
Vassil Panayotov et al. Used solely as measurement inputs for the
fricative-preservation quality gate; they are not shipped in the product.
