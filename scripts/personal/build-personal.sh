#!/bin/bash
set -euo pipefail
controller="$(cd "$(dirname "$0")/../.." && pwd -P)"
root="${ARDIA_PERSONAL_SOURCE:-$controller}"
[[ "$root" == /* && -e "$root/.git" ]] || { echo 'An absolute source checkout is required.' >&2; exit 1; }
output="${1:?usage: build-personal.sh <absolute output directory> <build number>}"
build_number="${2:?usage: build-personal.sh <absolute output directory> <build number>}"
[[ "$output" == /* && "$build_number" =~ ^[1-9][0-9]{3,}$ ]] || { echo 'Invalid output directory or personal build number.' >&2; exit 1; }
[[ ! -e "$output/Ardia.app" && ! -e "$output/dist" ]] || { echo 'Output already contains an app.' >&2; exit 1; }
target="${ARDIA_PERSONAL_TARGET:-$output/target}"
[[ "$target" == /* ]] || { echo 'The cargo target directory must be absolute.' >&2; exit 1; }
config() { node -e 'process.stdout.write(String(require(process.argv[1])[process.argv[2]]))' "$controller/scripts/personal/release-config.json" "$1"; }
channel="$(config channel)"
minimum_macos="$(config minimumSystemVersion)"
mkdir -p "$output/dist"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
export AC_LOCKED_AS=personal-release
cd "$root"
key="$(engine/engine-key.sh --platform macos HEAD)"
[[ "$key" =~ ^[a-f0-9]{40}$ ]] || { echo 'The candidate engine key is invalid.' >&2; exit 1; }
inputs=()
while IFS= read -r path; do inputs+=("$path"); done < <(engine/engine-key.sh --platform macos --paths)
[[ ${#inputs[@]} -gt 0 && -z "$(git status --porcelain -- "${inputs[@]}")" ]] || { echo 'Engine inputs differ from the candidate commit.' >&2; exit 1; }
unset ARDIACORE_FRAMEWORK ARDIACORE_ENGINE_COMMIT GPUI_TREE GPUI_SKIP_BUILD GPUI_ALLOW_DIRTY
export ARDIA_ENGINE_CACHE="$output/engines"
export ARDIACORE_PREBUILT_REPO=ardia-browser/ardia
framework="$(scripts/build-gpui-macos.sh --release --print-framework)"
engine="$ARDIA_ENGINE_CACHE/${key:0:12}"
[[ "$framework" == "$engine/Chromium Framework.framework" && -f "$engine/.complete" ]] || { echo 'The build did not resolve the exact published engine.' >&2; exit 1; }
read -r resolved release < "$engine/.complete"
[[ "$resolved" == "$key" && -n "$release" ]] || { echo 'The downloaded engine is not the candidate engine.' >&2; exit 1; }
. scripts/lib/releases.sh
if declare -F app_version >/dev/null; then source_version="$(app_version)"; else source_version="$(mac_marketing_version)"; fi
version="$(apple_version_of "$source_version")"
printf 'Building the Release app %s on engine %s.\n' "$version" "${key:0:12}"
scripts/release/gpui-archive.sh "$output/dist" "$framework" "$target" "$version-nightly.$build_number" "$build_number" "$channel" "$minimum_macos" \
  > "$output/build.log" 2>&1
app="$output/Ardia.app"
ditto "$output/dist/Ardia.xcarchive/Products/Applications/Ardia.app" "$app"
cp "$output/dist/gpui-build.log" "$output/gpui-build.log"
plutil -replace ArdiaEngineMatch -string exact "$app/Contents/Info.plist"
plutil -replace ArdiaEngineKey -string "$key" "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources/Licenses"
cp "$root"/LICENSE* "$root/NOTICE" "$app/Contents/Resources/Licenses/"
node "$controller/scripts/personal/configure-bundle.mjs" "$app" "$build_number"
git rev-parse HEAD > "$output/source-commit.txt"
printf 'match=exact key=%s release=%s\n' "$key" "$release" > "$output/engine.json"
printf 'Built personal candidate: %s\n' "$app"
