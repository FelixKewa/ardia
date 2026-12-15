#!/bin/bash
# usage: check-merge.sh [<checkout>]
# Type-checks every test target the nightly gate compiles (the expect_tests lines of
# scripts/personal/check-candidate.sh) without building or running a test, so an upstream merge
# that breaks a personal test fails here, before the push, instead of at the gate.
set -euo pipefail
case "${1:-}" in -h | --help) sed -n '2,5{s/^# \{0,1\}//;p;}' "$0"; exit 0 ;; esac
[[ $# -le 1 ]] || { sed -n '2s/^# //p' "$0" >&2; exit 64; }
cd "${1:-$(dirname "$0")/../..}"
gate=scripts/personal/check-candidate.sh
[[ -f "$gate" ]] || { echo "check-merge: no $gate in $(pwd)" >&2; exit 66; }
targets="$(awk '/^expect_tests / {
  package = ""; selector = "--tests"
  for (i = 2; i <= NF; i++) {
    if ($i == "-p") { package = $(i + 1); i++ }
    else if ($i == "--lib") selector = "--lib"
    else if ($i == "--test") { selector = "--test " $(i + 1); i++ }
  }
  if (package == "") { print "check-merge: an expect_tests line names no package: " $0 > "/dev/stderr"; exit 65 }
  print package "\t" selector
}' "$gate" | awk '!seen[$0]++')"
[[ -n "$targets" ]] || { echo "check-merge: $gate lists no expect_tests targets" >&2; exit 65; }
while IFS=$'\t' read -r package selector; do
  printf 'check-merge: cargo check --locked --profile test -p %s %s\n' "$package" "$selector"
  cargo check --locked --profile test -p "$package" $selector
done <<< "$targets"
echo "check-merge: every gate test target type-checks"
