#!/bin/sh
# Builds once, then runs the three groups of tests side by side.
cd "$(dirname "$0")" && cargo test --offline --no-run 2>&1 | grep -E '^(error|warning)' -A12
out=target/test-output; mkdir -p "$out"
cargo test --offline --test rooms -- --nocapture > "$out/rooms" 2>&1 & a=$!
cargo test --offline --test crash -- --nocapture > "$out/crash" 2>&1 & b=$!
cargo test --offline --test entering -- --nocapture > "$out/entering" 2>&1 & c=$!
wait $a; x=$?; wait $b; y=$?; wait $c; z=$?
grep -hE '^test |panicked|caught up|changes to|reported as|result:' -A2 "$out/rooms" "$out/entering" "$out/crash" | grep -vE '^--|^$|^note'
exit $((x + y + z))
