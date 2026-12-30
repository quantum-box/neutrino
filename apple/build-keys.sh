#!/bin/bash
# Builds the shared library (keys, encrypted chats and storage) for the Simulator and the Mac. Run it after changing ../keys, ../e2ee or ../vault.
# A real iPhone also needs: rustup target add aarch64-apple-ios, then ./build-keys.sh aarch64-apple-ios
set -euo pipefail
cd "$(dirname "$0")/../vault"
export IPHONEOS_DEPLOYMENT_TARGET=18.0 MACOSX_DEPLOYMENT_TARGET=15.0
for target in "${@:-aarch64-apple-ios-sim aarch64-apple-darwin}"; do
  for t in $target; do cargo build --release --target "$t"; done
done
