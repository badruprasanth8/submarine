#!/usr/bin/env bash
set -euo pipefail

for command_name in pactl pw-cli pw-link; do
  if ! command -v "$command_name" >/dev/null 2>&1; then
    echo "$command_name is required for the PipeWire virtual microphone harness" >&2
    exit 2
  fi
done

for pattern in sink_name=fake_mic_feed sink_name=clearvoice_feed source_name=clearvoice_microphone; do
  pactl list short modules 2>/dev/null | awk -v pattern="$pattern" 'index($0, pattern) {print $1}' |
    while read -r module_id; do
      pactl unload-module "$module_id" 2>/dev/null || true
    done
done

pw-cli ls Node 2>/dev/null | awk '
  /^[[:space:]]*id / { id=$2; gsub(",", "", id) }
  /node.name = "clearvoice_microphone"/ { print id }
' | while read -r node_id; do
  pw-cli destroy "$node_id" 2>/dev/null || true
done

pactl load-module module-null-sink \
  sink_name=fake_mic_feed \
  rate=48000 channels=1 \
  sink_properties=device.description=Submarine_Test_Input >/dev/null

pactl load-module module-null-sink \
  sink_name=clearvoice_feed \
  rate=48000 channels=1 \
  sink_properties=device.description=Submarine_Processed_Output >/dev/null

pw-cli create-node adapter \
  '{ factory.name=support.null-audio-sink node.name="clearvoice_microphone" node.description="Submarine Microphone" media.class=Audio/Source/Virtual audio.position=[ FL ] object.linger=true }' >/dev/null

linked=0
for _ in 1 2 3 4 5 6 7 8 9 10; do
  if pw-link clearvoice_feed:monitor_MONO clearvoice_microphone:input_FL 2>/dev/null; then
    linked=1
    break
  fi
  sleep 0.2
done
if ((linked == 0)); then
  echo "failed to link clearvoice_feed monitor to clearvoice_microphone" >&2
  exit 1
fi

echo "PipeWire virtual test devices ready: fake_mic_feed.monitor -> submarine-live -> clearvoice_microphone"
