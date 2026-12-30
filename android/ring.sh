#!/bin/bash
# Development only: stands in for Google. Hands what the server would send to the emulator, for a
# build without google-services.json. Start the server with PUSH_FILE=/tmp/push.jsonl, then:
# ./ring.sh /tmp/push.jsonl
set -euo pipefail
touch "$1"
tail -n 0 -F "$1" | jq --unbuffered -r 'select(.service == "google") | .payload | to_entries[] | "\(.key) \(.value)"' | while read -r name value; do
    adb shell am broadcast --receiver-foreground -n com.quantumbox.neutrino/dev.musubi.app.PushTrial --es "$name" "$value" </dev/null
done
