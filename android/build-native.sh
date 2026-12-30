#!/bin/bash
# Builds the shared library (keys, encrypted chats and storage) for Android phones and the emulator on
# this Mac. Run it after changing ../keys, ../e2ee, ../vault or native. Needs the NDK and
# rustup target add aarch64-linux-android
set -euo pipefail
cd "$(dirname "$0")"
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export ANDROID_NDK_ROOT="${ANDROID_NDK_ROOT:-$sdk/ndk/29.0.14206865}"
tools="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/darwin-x86_64/bin"
export PATH="$tools:$PATH"
export CC_aarch64_linux_android="$tools/aarch64-linux-android28-clang" AR_aarch64_linux_android="$tools/llvm-ar" RANLIB_aarch64_linux_android="$tools/llvm-ranlib"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
# OpenSSL cannot be built in a folder with a space in its path.
export CARGO_TARGET_DIR="${NATIVE_TARGET:-${TMPDIR:-/tmp}/android-native}"
(cd native && cargo ${TOOLCHAIN:-} build --release --locked --target aarch64-linux-android "$@")
mkdir -p app/src/main/jniLibs/arm64-v8a
"$tools/llvm-strip" -o app/src/main/jniLibs/arm64-v8a/libnative.so "$CARGO_TARGET_DIR/aarch64-linux-android/release/libnative.so"
