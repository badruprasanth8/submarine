# Fullband validation fixtures

Clips derived from LibriSpeech dev-clean (https://www.openslr.org/12),
licensed CC BY 4.0 — original corpus copyright (c) 2014 Vassil Panayotov,
LibriSpeech ASR corpus. Speakers are identified only by their corpus IDs;
clips are concatenated/remixed, no content modification.

- `target_enroll.flac` / `target_only.flac` — speaker 1272 (male, median
  pitch ~121 Hz measured), the enrolled target voice
- `interferer_174_alone.flac` — speaker 174 (male, ~143 Hz), the hard
  same-gender interferer probe
- `mix_1male_minus6.flac` — target + speaker 174 mixed 6 dB below the
  target: the realistic loud-nearby-talker operating point
- `mix_babble4_mixed.flac` — target + four mixed-gender talkers (1462,
  1673, 1919, 1988) at equal summed level: dense office babble

Generation recipe: `scripts/test-office-babble-fullband.sh` plus the
mixture construction documented in docs/office-babble.md. Fixtures are 16
kHz mono FLAC, lossless.
