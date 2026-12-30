# Reference speech fixtures

`librispeech_6930-75918-0000.wav` and `librispeech_6930-75918-0001.wav` are
utterances by LibriSpeech speaker 6930 from the LibriSpeech ASR corpus
test-clean split, licensed CC BY 4.0:
https://www.openslr.org/12 — attribution: "LibriSpeech ASR corpus,
Vassil Panayotov et al., CC BY 4.0". Derived from LibriVox public-domain
audiobook recordings.

Why they are here: the synthetic validation fixtures carry zero energy
above 3 kHz (measured 2026-12-30), which makes the whole suite blind to
fricative preservation — the 's'/'sh' consonant clipping that is the
most complained-about quality failure of aggressive noise suppression.
Real speech is required to measure it. These are reference inputs, not
generated artifacts, so they are committed despite validation-audio
otherwise holding only generated content.
