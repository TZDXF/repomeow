#!/usr/bin/env bash
# Verify Tauri's signed/notarized .app, then notarize and staple the final DMG.
# Required: APPLE_ID, APPLE_PASSWORD (app-specific), APPLE_TEAM_ID.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: macOS notarization must run on macOS" >&2
  exit 1
fi

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <target/release/bundle directory>" >&2
  exit 2
fi

for credential in APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID; do
  if [[ -z "${!credential:-}" ]]; then
    echo "error: $credential is required" >&2
    exit 1
  fi
done

bundle_dir=$1
shopt -s nullglob
apps=("$bundle_dir"/macos/*.app)
dmgs=("$bundle_dir"/dmg/*.dmg)
if [[ ${#apps[@]} -ne 1 || ${#dmgs[@]} -ne 1 ]]; then
  echo "error: expected exactly one .app and one .dmg under $bundle_dir" >&2
  exit 1
fi
app=${apps[0]}
dmg=${dmgs[0]}

# Do not accept a successful build as proof of signing: verify the Developer ID
# authority, hardened runtime, nested code, and the app's stapled notary ticket.
codesign --verify --deep --strict --verbose=2 "$app"
code_info=$(codesign --display --verbose=4 "$app" 2>&1)
grep -F 'Authority=Developer ID Application:' <<<"$code_info" >/dev/null
grep -F 'flags=0x10000(runtime)' <<<"$code_info" >/dev/null
xcrun stapler validate "$app"
spctl --assess --type exec --verbose=4 "$app"

codesign --verify --strict --verbose=2 "$dmg"

submission_json=$(mktemp -t repomeow-notary)
trap 'rm -f "$submission_json"' EXIT
submission_id=""
if ! xcrun notarytool submit "$dmg" \
  --apple-id "$APPLE_ID" \
  --password "$APPLE_PASSWORD" \
  --team-id "$APPLE_TEAM_ID" \
  --wait \
  --output-format json >"$submission_json"; then
  cat "$submission_json" >&2
  submission_id=$(plutil -extract id raw "$submission_json" 2>/dev/null || true)
  if [[ -n "$submission_id" ]]; then
    xcrun notarytool log "$submission_id" \
      --apple-id "$APPLE_ID" \
      --password "$APPLE_PASSWORD" \
      --team-id "$APPLE_TEAM_ID" >&2 || true
  fi
  exit 1
fi

status=$(plutil -extract status raw "$submission_json")
submission_id=$(plutil -extract id raw "$submission_json")
if [[ "$status" != "Accepted" ]]; then
  cat "$submission_json" >&2
  xcrun notarytool log "$submission_id" \
    --apple-id "$APPLE_ID" \
    --password "$APPLE_PASSWORD" \
    --team-id "$APPLE_TEAM_ID" >&2 || true
  exit 1
fi

xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=4 "$dmg"

echo "Apple signing and notarization verified:"
echo "  app: $app"
echo "  dmg: $dmg"
