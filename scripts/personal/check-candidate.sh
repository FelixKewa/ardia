#!/bin/bash
set -euo pipefail
source="${1:?usage: check-candidate.sh <candidate checkout>}"
[[ $# -eq 1 ]] || { echo 'usage: check-candidate.sh <candidate checkout>' >&2; exit 64; }
cd "$source"
work_dir="$(mktemp -d "${TMPDIR:-/tmp}/ardia-personal-checks.XXXXXX")"
trap 'rm -rf "$work_dir"' EXIT
expect_tests() {
  local log="$work_dir/tests.log"
  printf 'check-candidate: cargo test --locked %s\n' "$*"
  cargo test --locked "$@" 2>&1 | tee "$log"
  awk '/^test result: / { passed += $4; ignored += $8 } /^[0-9]+ passed, 0 failed$/ { passed += $1 } /^skipped: / { ignored += 1 }
    END { exit !(passed >= 1 && ignored == 0) }' "$log" \
    || { printf 'check-candidate: %s must run at least one test and ignore none.\n' "$*" >&2; exit 1; }
}
expect_tests -p ardia-state webkit_extensions
expect_tests -p ardia-app --lib webkit::extensions
expect_tests -p ardia-app --lib personal
expect_tests -p ardia-app --lib webkit::page::tests
expect_tests -p ardia-webkit --lib page::tests
expect_tests -p ardia-app --lib updater
expect_tests -p ardia-ui --lib settings_webkit_extensions
expect_tests -p ardia-ui --lib full_screen_sidebar
expect_tests -p ardia-app --test webkit_extensions
