#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/personal/launch-gpui-kimchi.sh [--skip-build] [--no-open]

Builds the GPUI Ardia with the published engine and opens it as Ardia Kimchi, a
separate development copy: bundle id dev.ardia.browser.kimchi, its own data folder
~/ardia-kimchi-dev/data, test credential storage, no update feed and no claim on
links or files. It never reads or changes the installed browser or its profile.

  --skip-build   Reuse the app already built in ~/ardia-kimchi-dev/app
  --no-open      Build and sign it without opening it
  -h, --help     Print this help
EOF
}

fail() {
  printf 'launch-gpui-kimchi: %s\n' "$*" >&2
  exit 1
}

skip_build=0
open_app=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) skip_build=1 ;;
    --no-open) open_app=0 ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 64
      ;;
  esac
  shift
done

[[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || fail "an Apple Silicon Mac is required"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
home="$HOME/ardia-kimchi-dev"
data="$home/data"
out="$home/app"
app="$out/Ardia.app"
executable="$app/Contents/MacOS/ardia"
bundle_id="dev.ardia.browser.kimchi"
[[ ${#data} -le 82 ]] || fail "$data is too long for the app's control socket"
[[ "$data" != *\"* && "$data" != *\\* ]] || fail "the home folder's path can't hold quotes or backslashes"

if ps -axo command= | awk -v exe="$executable" 'index($0, exe) == 1 { found = 1 } END { exit !found }'; then
  fail "Ardia Kimchi is running; quit it first"
fi

if [[ -z "${DEVELOPER_DIR:-}" && -d /Applications/Xcode.app/Contents/Developer ]]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

if [[ $skip_build -eq 0 ]]; then
  "$root/scripts/build-gpui-macos.sh" --out "$out"
fi
[[ -x "$executable" ]] || fail "there is no app at $app; run it without --skip-build"

info="$app/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string "$bundle_id" "$info"
plutil -replace CFBundleName -string "Ardia Kimchi" "$info"
plutil -replace CFBundleDisplayName -string "Ardia Kimchi" "$info"
plutil -replace LSEnvironment -json "{\"ARDIA_DATA_DIR\":\"$data\"}" "$info"
for key in CFBundleURLTypes CFBundleDocumentTypes NSUserActivityTypes NSServices SUFeedURL; do
  if plutil -extract "$key" raw "$info" >/dev/null 2>&1; then
    plutil -remove "$key" "$info"
  fi
done

codesign --force --deep --sign - "$app"
codesign --force --sign - --entitlements "$root/crates/ardia-app/resources/Ardia.entitlements" "$app"
codesign --verify --deep --strict "$app"

mkdir -p "$data"
chmod 700 "$home" "$data"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

printf 'launch-gpui-kimchi: %s is ready; its data is in %s\n' "$app" "$data"
if [[ $open_app -eq 1 ]]; then
  open -n --env "ARDIA_DATA_DIR=$data" "$app"
fi
