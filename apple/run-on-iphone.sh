#!/bin/bash
# Builds the app for one real iPhone, installs it and opens it. Development only.
# Usage: ./run-on-iphone.sh <iPhone UDID> <this Mac's address on the VPN>
# The server must run with DEVICE_BIND=<that address>:8787 DEVICE_IP=<the iPhone's address on the VPN>.
set -euo pipefail
cd "$(dirname "$0")"
udid=$1 mac=$2
# Plain HTTP to this one address, in this build only: the VPN encrypts the way there.
trap 'xcodegen generate > /dev/null' EXIT
xcodegen generate > /dev/null
b=/usr/libexec/PlistBuddy k=":NSAppTransportSecurity:NSExceptionDomains"
$b -c "Add $k dict" -c "Add $k:$mac dict" -c "Add $k:$mac:NSExceptionAllowsInsecureHTTPLoads bool true" Musubi/Info.plist
xcodebuild -project Musubi.xcodeproj -scheme Musubi -destination 'generic/platform=iOS' -derivedDataPath build/device \
  DEVELOPMENT_TEAM="${TEAM:?set TEAM to your Apple developer team}" CODE_SIGN_STYLE=Automatic CHAT_SERVER="$mac:8787" build | grep -E 'error:|BUILD'
xcrun devicectl device install app --device "$udid" build/device/Build/Products/Debug-iphoneos/Musubi.app > /dev/null
xcrun devicectl device process launch --terminate-existing --device "$udid" dev.musubi.app
