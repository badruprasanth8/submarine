#!/usr/bin/env bash
set -euo pipefail

if ! pactl list short sinks | grep -Eq '(^|[[:space:]])fake_mic_feed([[:space:]]|$)'; then
  pactl load-module module-null-sink \
    sink_name=fake_mic_feed \
    rate=16000 channels=1 \
    sink_properties=device.description=Submarine_Test_Input >/dev/null
fi

if ! pactl list short sinks | grep -Eq '(^|[[:space:]])clearvoice_feed([[:space:]]|$)'; then
  pactl load-module module-null-sink \
    sink_name=clearvoice_feed \
    rate=48000 channels=1 \
    sink_properties=device.description=Submarine_Processed_Output >/dev/null
fi

if ! pactl list short sources | grep -Eq '(^|[[:space:]])clearvoice_microphone([[:space:]]|$)'; then
  pactl load-module module-remap-source \
    master=clearvoice_feed.monitor \
    source_name=clearvoice_microphone \
    source_properties=device.description=Submarine_Microphone >/dev/null
fi

echo "Virtual test devices ready: fake_mic_feed.monitor -> submarine-live -> clearvoice_microphone"
