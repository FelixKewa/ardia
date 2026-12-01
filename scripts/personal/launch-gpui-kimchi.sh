#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/personal/launch-gpui-kimchi.sh [options]

Builds the GPUI Ardia and opens it as Ardia Kimchi, a separate development copy:
bundle id dev.ardia.browser.kimchi, its own data folder ~/ardia-kimchi-dev/data,
test credential storage, no update feed and no claim on links or files. It never
reads or changes the installed browser or its profile. A new data folder gets one
profile that opens Netflix, YouTube, Viki and Kimchi Reader in WebKit. After a
build, extension records kept in the data folder by an earlier build move into its
Chromium folder, where the app reads them.

  --framework <path>  Bundle this Chromium Framework.framework instead of the
                      published engine, which is downloaded if it isn't cached
  --offline           Download nothing; needs --framework. The build runs with
                      network connections blocked, calls cargo directly rather
                      than through the shared build slots, and uses only crates
                      already on this Mac. uBlock Origin, the WebKit content rules
                      and the HSTS list are left out unless an earlier build in the
                      same cargo target folder already fetched them
  --extension <folder>
                      Load this unpacked extension into the profile with exactly
                      the grants below, with the app hidden. The control setting
                      is on only while this runs
  --permissions <a,b> Extension APIs to allow
  --origins <a,b>     Website patterns to allow
  --fingerprint <sha256>
                      Load it only if the folder has this fingerprint
  --skip-build        Reuse the app already built in ~/ardia-kimchi-dev/app
  --no-open           Build and sign it without opening it
  -h, --help          Print this help
EOF
}

fail() {
  printf 'launch-gpui-kimchi: %s\n' "$*" >&2
  exit 1
}

skip_build=0
open_app=1
offline=0
framework=""
extension=""
grants=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --framework)
      [[ $# -ge 2 && -n "$2" ]] || fail "--framework needs a path"
      framework="$2"
      shift
      ;;
    --offline) offline=1 ;;
    --extension)
      [[ $# -ge 2 && -n "$2" ]] || fail "--extension needs a folder"
      extension="$2"
      shift
      ;;
    --permissions | --origins | --fingerprint)
      [[ $# -ge 2 && -n "$2" ]] || fail "$1 needs a value"
      grants+=("$1" "$2")
      shift
      ;;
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
[[ -n "$extension" || ${#grants[@]} -eq 0 ]] || fail "--permissions, --origins and --fingerprint need --extension"
[[ -z "$extension" || -f "$extension/manifest.json" ]] || fail "$extension holds no manifest.json"
command -v node >/dev/null || fail "Node is required to set up the data folder"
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
  build=("$root/scripts/build-gpui-macos.sh" --out "$out")
  if [[ -n "$framework" ]]; then
    [[ -x "$framework/Chromium Framework" ]] || fail "$framework holds no Chromium Framework"
    build+=(--framework "$framework")
  fi
  if [[ $offline -eq 1 ]]; then
    [[ -n "$framework" ]] || fail "--offline needs --framework <Chromium Framework.framework>"
    printf 'launch-gpui-kimchi: building with network connections blocked; warnings about lists it could not prepare are expected\n'
    target="${CARGO_TARGET_DIR:-$root/target}"
    [[ "$target" == /* ]] || target="$root/$target"
    blocked=(/usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network-outbound (remote ip))'
      env CARGO_TARGET_DIR="$target" CARGO_NET_OFFLINE=true RUSTC_WRAPPER=)
    "${blocked[@]}" cargo build --locked -p ardia-app --manifest-path "$root/Cargo.toml"
    "${blocked[@]}" cargo build --locked -p ardia-plugin-host --manifest-path "$root/packages/plugin-broker/Cargo.toml"
    "${blocked[@]}" "${build[@]}" --skip-build
  else
    "${build[@]}"
  fi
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
earlier_records="$data/WebKit Extensions"
records="$data/Chromium/WebKit Extensions"
if [[ $skip_build -eq 0 && -d "$earlier_records" && ! -L "$earlier_records" ]]; then
  [[ ! -e "$records" ]] || fail "extension records are in both $earlier_records and $records; keep the one to use and move the other away"
  mkdir -p "$data/Chromium"
  mv "$earlier_records" "$records"
  printf 'launch-gpui-kimchi: moved the extension records into %s\n' "$records"
fi
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

prepare=(node "$root/scripts/personal/gpui-kimchi-prepare.mjs" --app "$app" --data "$data")
if [[ -n "$extension" ]]; then
  prepare+=(--extension "$extension" ${grants[@]+"${grants[@]}"})
fi
"${prepare[@]}"

printf 'launch-gpui-kimchi: %s is ready; its data is in %s\n' "$app" "$data"
if [[ $open_app -eq 1 ]]; then
  open -n --env "ARDIA_DATA_DIR=$data" "$app"
fi
