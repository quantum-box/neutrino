#!/bin/bash
# Builds the app for one real iPhone, installs it and opens it. Development only.
# Usage: ./run-on-iphone.sh <iPhone UDID> <server>
# <server> is https://..., or this Mac's address on the VPN. For the Mac, the server must run with
# DEVICE_BIND=<that address>:8787 DEVICE_IP=<the iPhone's address on the VPN>.
# The first time, Xcode registers the app and this iPhone with the team, and allows it "Sign in with Apple"
# and to open the server's links.
set -euo pipefail
cd "$(dirname "$0")"
udid=$1 server=$2 links=links.invalid
trap 'xcodegen generate > /dev/null' EXIT
xcodegen generate > /dev/null
if [[ $server != https://* ]]; then
  # Plain HTTP to this one address, in this build only: the VPN encrypts the way there.
  b=/usr/libexec/PlistBuddy k=":NSAppTransportSecurity:NSExceptionDomains"
  $b -c "Add $k dict" -c "Add $k:$server dict" -c "Add $k:$server:NSExceptionAllowsInsecureHTTPLoads bool true" Musubi/Info.plist
  server=$server:8787
else
  links=${server#https://} links=${links%%/*}
fi
xcodebuild -project Musubi.xcodeproj -scheme Musubi -destination 'generic/platform=iOS' -derivedDataPath build/device -allowProvisioningUpdates \
  DEVELOPMENT_TEAM="${TEAM:?set TEAM to your Apple developer team}" CODE_SIGN_STYLE=Automatic CHAT_SERVER="$server" LINK_HOST="$links" build | grep -E 'error:|BUILD'
xcrun devicectl device install app --device "$udid" build/device/Build/Products/Debug-iphoneos/Musubi.app > /dev/null
xcrun devicectl device process launch --terminate-existing --device "$udid" com.quantumbox.neutrino
