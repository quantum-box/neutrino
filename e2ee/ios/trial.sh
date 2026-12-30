#!/bin/zsh
# Runs the whole iPhone trial from an empty state. Needs the installed trial app and the runner.
# The files removed here are the trial's own test data.
# trial.sh <simulator id> <working folder with runner> <friend program>
D=$1; T=$2; F=$3
xcrun simctl terminate $D app.e2ee.trial 2>/dev/null
G=$(xcrun simctl get_app_container $D app.e2ee.trial group.app.e2ee.trial)
rm -f "$G"/device.db "$G"/extension.log "$T"/server.db "$T"/friend.db
$F $T read
start() { SIMCTL_CHILD_TRIAL_BUSY=$1 SIMCTL_CHILD_TRIAL_SERVER=$T/server.db xcrun simctl launch $D app.e2ee.trial >/dev/null; }
notified() { SIMCTL_CHILD_TRIAL_FOLDER="$G" xcrun simctl spawn $D $T/runner $1; }
start 1
for i in $(seq 1 60); do sleep 1; [ "$(sqlite3 "$T/server.db" "SELECT count(*) FROM packages WHERE account = '太郎'")" = 20 ] && break; done
$F $T invite 太郎 || exit 1
sleep 2; xcrun simctl terminate $D app.e2ee.trial
echo "-- app stopped"; $F $T say "土曜は11時に駅の改札でいい？"; notified 1
echo "-- app busy"; start 1; sleep 10
(for i in $(seq 1 60); do $F $T say "その$i"; done) &
notified 60 > $T/out.txt; wait
sleep 2; xcrun simctl io $D screenshot $T/busy.png >/dev/null 2>&1; xcrun simctl terminate $D app.e2ee.trial
echo "notifications: $(wc -l < "$G/extension.log"), ok: $(grep -c '^ok' "$G/extension.log")"; grep -v '^ok' "$G/extension.log" | head -5
echo "slowest, largest:"; cut -f2,3 "$G/extension.log" | sort -rn | head -1; cut -f3 "$G/extension.log" | sort -rn | head -1
echo "file, messages, missing, refused:"; sqlite3 "$G/device.db" "PRAGMA integrity_check; SELECT count(*), sum(missing) FROM messages; SELECT count(*) FROM refused;"
echo "readable text at the server: $(grep -c "駅の改札" $T/server.db)"
