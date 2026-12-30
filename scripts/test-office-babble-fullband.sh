#!/usr/bin/env bash
# Fullband office-babble validation: the realistic loud-office scenario on
# native fullband speech. The original harness (test-office-babble.sh) runs
# on 8 kHz telephone-bandwidth fixtures upsampled to 16 kHz — blind above
# 4 kHz, where the extraction model gets much of its speaker discrimination
# (docs/office-babble.md, 2026-12-31 listening pass). This harness measures
# the real operating points: a same-gender interferer at the levels a close
# headset mic actually produces, plus dense mixed-gender babble.
#
# Fixtures: vendored LibriSpeech dev-clean clips (CC BY 4.0) in
# validation-audio/fullband/ — see ATTRIBUTION.md there. Target male spk1272
# (median pitch ~121 Hz), male interferer spk174 (~143 Hz) — the hard
# same-gender case. Gates are regression floors at the measured frontier
# with margin, not aspirations.
set -euo pipefail

work="${1:-validation-office-babble-fullband}"
mkdir -p "$work"

fixtures=validation-audio/fullband
for f in target_enroll target_only interferer_174_alone mix_1male_minus6 mix_babble4_mixed; do
  ffmpeg -v error -y -i "$fixtures/$f.flac" -acodec pcm_s16le -ac 1 -ar 16000 "$work/$f.wav"
done

cargo build --release -q -p submarine-bench

for f in target_only interferer_174_alone mix_1male_minus6 mix_babble4_mixed; do
  ./target/release/submarine-bench "$work/$f.wav" "$work/target_enroll.wav" "$work/enh_$f.wav" 40 >/dev/null
done

python3 scripts/check-office-babble-fullband.py \
  --work "$work" \
  --json-out "$work/report.json"
cat "$work/report.json"
