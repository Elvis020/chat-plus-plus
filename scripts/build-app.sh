#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mode="${CHAT_BUILD_MODE:-local}"
extra_features="${CHAT_CARGO_FEATURES:-}"
# Optional gitignored local-only build config (never present on GitHub Actions).
if [ -z "${GITHUB_ACTIONS:-}" ] && [ -f ".local-build-features" ]; then
  if [ -z "$extra_features" ]; then
    extra_features=$(tr '\n' ',' < ".local-build-features" | sed 's/,[ ,]*$//; s/ //g')
  fi
fi
if [ -z "${GITHUB_ACTIONS:-}" ] && [ -f ".local-build-env" ]; then
  # shellcheck disable=SC1091
  . "./.local-build-env"
fi
# GPUI normally compiles Metal shaders during the build. A cached Cargo tree can
# still make a usable local build without an installed Metal SDK by stitching
# the verified runtime shader source instead. Do not use this fallback when
# Metal is available: precompiled shaders remain the normal release path.
if ! xcrun --sdk macosx metal -v >/dev/null 2>&1; then
  if [ -n "$extra_features" ]; then
    extra_features="${extra_features},gpui/runtime_shaders"
  else
    extra_features="gpui/runtime_shaders"
  fi
  printf 'Metal SDK unavailable; using GPUI runtime shaders.\n' >&2
fi
feature_flags=""
if [ -n "$extra_features" ]; then
  feature_flags="--features $extra_features"
fi
printf '%s\n' 'CHAT_BUILD_STAGE Compile'
case "$mode" in
  debug) cargo build --locked $feature_flags ;;
  local) cargo build --profile local --locked $feature_flags ;;
  release) cargo build --release --locked $feature_flags ;;
  *) printf "Unknown build mode: %s\n" "$mode" >&2; exit 1 ;;
esac
printf '%s\n' 'CHAT_BUILD_STAGE Bundle'
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
app="build/Chat++.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/$mode/chat" "$app/Contents/MacOS/chat"
scripts/build-voice.sh "$app/Contents/MacOS"
icon_key=""
if [ -f assets/AppIcon.icns ]; then
  cp assets/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
  icon_key="<key>CFBundleIconFile</key><string>AppIcon</string>"
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>chat</string>
<key>CFBundleIdentifier</key><string>uk.co.degreat.Chat</string>
<key>CFBundleName</key><string>Chat++</string>
<key>CFBundleDisplayName</key><string>Chat++</string>
$icon_key
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppleEventsUsageDescription</key><string>Chat uses Automation and Accessibility to run workflows and assist across apps on your Mac.</string>
<key>NSMicrophoneUsageDescription</key><string>Chat listens only while you're dictating a prompt.</string>
</dict></plist>
PLIST
# macOS remembers privacy grants (Documents, Screen Recording, ...) by the
# app's signature. An ad-hoc signature is just a hash of this build, so every
# update would look like a new app and ask again. A real identity keeps the
# grants across builds. In order: CHAT_SIGN_IDENTITY if set, else the identity
# saved by `install-app.sh --choose-identity` (if still in the keychain), else
# the first Developer ID or Apple Development certificate.
printf '%s\n' 'CHAT_BUILD_STAGE Sign'
saved_identity_file=".signing-identity"
identity="${CHAT_SIGN_IDENTITY:-}"
identities=$(security find-identity -v -p codesigning 2>/dev/null || true)
if [ -z "$identity" ] && [ -f "$saved_identity_file" ]; then
  saved=$(tr -d '[:space:]' < "$saved_identity_file")
  if [ -n "$saved" ] && printf '%s\n' "$identities" | grep -qF "$saved"; then
    identity="$saved"
  else
    printf 'Saved signing identity %s is no longer in the keychain; run install-app.sh --choose-identity to pick another.\n' "$saved" >&2
  fi
fi
if [ -z "$identity" ]; then
  for kind in "Developer ID Application" "Apple Development"; do
    identity=$(printf '%s\n' "$identities" | sed -n "s/^ *[0-9][0-9]*) \([0-9A-F]\{40\}\) \"$kind: .*\"$/\1/p" | head -n 1)
    [ -n "$identity" ] && break
  done
elif [ "$identity" != "-" ] && ! printf '%s' "$identity" | grep -qE '^[0-9A-Fa-f]{40}$'; then
  # Resolve a certificate common name (such as Authority=... from install-app.sh)
  # to a unique SHA-1 hash so duplicate keychain entries never fail codesign as ambiguous.
  resolved=""
  if [ -f "$saved_identity_file" ]; then
    saved=$(tr -d '[:space:]' < "$saved_identity_file")
    if [ -n "$saved" ] && printf '%s\n' "$identities" | grep -F "$saved" | grep -qF "\"$identity\""; then
      resolved="$saved"
    fi
  fi
  if [ -z "$resolved" ]; then
    resolved=$(printf '%s\n' "$identities" | grep -F "\"$identity\"" | sed -n 's/^ *[0-9][0-9]*) \([0-9A-F]\{40\}\) ".*"$/\1/p' | head -n 1)
  fi
  [ -n "$resolved" ] && identity="$resolved"
fi
if [ -z "$identity" ]; then
  identity="-"
fi
if [ "$identity" = "-" ]; then
  if [ "${CHAT_REQUIRE_SIGN_IDENTITY:-}" = "1" ]; then
    printf 'Replacing the signed Chat app requires a signing identity. Choose it with install-app.sh --choose-identity or set CHAT_SIGN_IDENTITY.\n' >&2
    exit 1
  fi
  printf 'No signing identity found: signing ad hoc, so macOS will ask for permissions again after each update.\n' >&2
fi
if [ "$identity" = "-" ]; then
  codesign --force --deep --sign "-" "$app"
else
  # Hardened Runtime + secure timestamp are required for Apple notarization.
  codesign --force --deep --options runtime --timestamp --sign "$identity" "$app"
fi
printf 'Built %s (signed by %s)\n' "$app" "$identity"
