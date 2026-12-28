#!/bin/bash
# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.
#
# Signs the app in a disk image of build.sh and lets Apple check it, so that macOS opens downloaded copies:
# bash installer/macos/sign.sh Alp.dmg. The image is replaced.
#
# Needs the Xcode Command Line Tools and these variables:
# MACOS_CERTIFICATE           the "Developer ID Application" certificate with its key, as PKCS #12 in Base64
# MACOS_CERTIFICATE_PASSWORD  the password of that
# APPLE_API_KEY               the content of a team key for the App Store Connect API
# APPLE_API_KEY_ID, APPLE_API_ISSUER

set -euo pipefail
image=$1
entitlements=$(cd "$(dirname "$0")" && pwd)/entitlements.plist

work=$(mktemp -d)
keychain=$work/sign.keychain-db
before=$(security list-keychains -d user | tr -d '"')
clean() {
  # shellcheck disable=SC2086
  security list-keychains -d user -s $before
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT

# A keychain of its own, which goes at the end
password=$(uuidgen)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
base64 --decode <<< "$MACOS_CERTIFICATE" > "$work/certificate.p12"
security import "$work/certificate.p12" -k "$keychain" -f pkcs12 -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
rm "$work/certificate.p12"
# Otherwise, macOS asks in a window whether codesign may use the key.
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
# shellcheck disable=SC2086
security list-keychains -d user -s "$keychain" $before
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Developer ID Application/ { print $2; exit }')
if [ -z "$identity" ]; then
  echo "The certificate cannot sign apps."
  exit 1
fi
printf '%s\n' "$APPLE_API_KEY" > "$work/key.p8"
key=(--key "$work/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER")

# Lets Apple check a file, and waits for the answer.
notarize() {
  xcrun notarytool submit "$1" "${key[@]}" --wait --timeout 40m --output-format plist > "$work/answer.plist"
  local status id
  status=$(/usr/libexec/PlistBuddy -c 'Print :status' "$work/answer.plist")
  id=$(/usr/libexec/PlistBuddy -c 'Print :id' "$work/answer.plist")
  echo "Apple says about $(basename "$1"): $status"
  if [ "$status" != Accepted ]; then
    xcrun notarytool log "$id" "${key[@]}" || true
    exit 1
  fi
}

mkdir "$work/image"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mounted" "$image"
ditto "$work/mounted/Alp.app" "$work/image/Alp.app"
hdiutil detach -quiet "$work/mounted"
app=$work/image/Alp.app

# Apple only accepts apps with the hardened runtime and the time from its server.
codesign --force --options runtime --timestamp --entitlements "$entitlements" --sign "$identity" "$app"
codesign --verify --strict --verbose=2 "$app"
ditto -c -k --keepParent "$app" "$work/Alp.zip"
notarize "$work/Alp.zip"
# With the answer in the app, it also opens without the internet.
xcrun stapler staple "$app"

ln -s /Applications "$work/image/Applications"
hdiutil create -quiet -ov -volname Alp -srcfolder "$work/image" -format UDZO "$work/Alp.dmg"
codesign --timestamp --sign "$identity" "$work/Alp.dmg"
notarize "$work/Alp.dmg"
xcrun stapler staple "$work/Alp.dmg"

# What macOS itself checks before it opens a downloaded copy
spctl --assess --type execute --verbose=2 "$app"
spctl --assess --type open --context context:primary-signature --verbose=2 "$work/Alp.dmg"
mv "$work/Alp.dmg" "$image"
