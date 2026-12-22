#!/bin/bash
# Builds the macOS application for distribution outside the App Store.
# YAPPER_APPLE_TEAM signs it with that team's "Developer ID Application" certificate.
# YAPPER_NOTARY_PROFILE also notarizes it, with credentials saved by `xcrun notarytool store-credentials`.
set -euo pipefail
cd "$(dirname "$0")/../.."

team=${YAPPER_APPLE_TEAM:-}
profile=${YAPPER_NOTARY_PROFILE:-}
output=dist/macos
work=.tmp/mac-release

if [[ -n $profile && -z $team ]]; then
  echo "Set YAPPER_APPLE_TEAM too: Apple notarizes only applications signed with a Developer ID." >&2
  exit 1
fi

if [[ -n $team ]]; then
  signing=(CODE_SIGN_IDENTITY="Developer ID Application" DEVELOPMENT_TEAM="$team" OTHER_CODE_SIGN_FLAGS=--timestamp)
else
  signing=(CODE_SIGN_IDENTITY=-)
fi

rm -rf "$work/Yapper.xcarchive"
mkdir -p "$output" "$work"
xcodebuild -quiet -project apps/mobile/ios/Yapper.xcodeproj -scheme YapperMac -configuration Release \
  -destination 'generic/platform=macOS' -derivedDataPath "$work/build" -archivePath "$work/Yapper.xcarchive" \
  ARCHS=arm64 CODE_SIGN_STYLE=Manual "${signing[@]}" archive

app=$work/Yapper.xcarchive/Products/Applications/Yapper.app
codesign --verify --deep --strict "$app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
name=Yapper-$version-macos-arm64.zip

if [[ -n $profile ]]; then
  ditto -c -k --keepParent "$app" "$work/notarize.zip"
  xcrun notarytool submit "$work/notarize.zip" --keychain-profile "$profile" --wait
  xcrun stapler staple "$app"
  spctl --assess --type execute "$app"
fi

rm -f "$output/$name"
ditto -c -k --keepParent "$app" "$output/$name"
(cd "$output" && shasum -a 256 "$name" >"$name.sha256")
echo "Created $output/$name"
if [[ -z $team ]]; then
  echo "It has only a local signature, so another Mac will refuse to open it." >&2
elif [[ -z $profile ]]; then
  echo "It is signed but not notarized, so another Mac will warn before opening it." >&2
fi
