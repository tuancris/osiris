#!/usr/bin/env bash
# Diff, merge and change-popup tests, each on its own hidden desktop: diff_tests.sh <test exe> <picture dir>
cd "$(dirname "$0")/../.."; mkdir -p "$2"; bad=0; pids=()
for t in $("$1" --list --format=terse 2>/dev/null | tr -d '\r' | sed -n 's/^\(.*diff::tests::.*\): test$/\1/p'); do
    ( OSIRIS_SNAPSHOT_DIR="$(cygpath -w "$(realpath "$2")")" OSIRIS_QA_HOME="$(cygpath -w "$PWD/target/hidden-diff-${t##*::}")" \
      RUST_MIN_STACK=67108864 python app/tools/hidden_tests.py "$1" --exact "$t" >/dev/null 2>&1
      rc=$?; echo "$t rc=$rc"; exit $rc ) & pids+=($!)
done
for p in "${pids[@]}"; do wait "$p" || bad=1; done
exit $bad
