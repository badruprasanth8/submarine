#!/usr/bin/env bash
set -euo pipefail

for pattern in sink_name=fake_mic_feed sink_name=clearvoice_feed source_name=clearvoice_microphone; do
  pactl list short modules | awk -v pattern="$pattern" 'index($0, pattern) {print $1}' |
    while read -r module_id; do
      pactl unload-module "$module_id" 2>/dev/null || true
    done
done

if command -v pw-cli >/dev/null 2>&1; then
  pw_nodes="$(pw-cli ls Node 2>/dev/null || true)"
  printf '%s\n' "$pw_nodes" | awk '
    /^[[:space:]]*id / { id=$2; gsub(",", "", id) }
    /node.name = "clearvoice_microphone"/ { print id }
  ' | while read -r node_id; do
    pw-cli destroy "$node_id" 2>/dev/null || true
  done
fi

pactl load-module module-null-sink \
  sink_name=fake_mic_feed \
  rate=48000 channels=1 \
  sink_properties=device.description=Submarine_Test_Input >/dev/null

pactl load-module module-null-sink \
  sink_name=clearvoice_feed \
  rate=48000 channels=1 \
  sink_properties=device.description=Submarine_Processed_Output >/dev/null

pactl load-module module-remap-source \
  master=clearvoice_feed.monitor \
  source_name=clearvoice_microphone \
  source_properties=device.description=Submarine_Microphone >/dev/null

echo "Virtual test devices ready: fake_mic_feed.monitor -> submarine-live -> clearvoice_microphone"
