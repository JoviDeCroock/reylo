#!/usr/bin/env bash
# test-shard.sh <package> <test target> <k> <n>: runs the k-th of n shares of a cargo test target's tests, for
# test.yml's engine parts. The target lists its own tests, and every n-th of them by name makes a share, so a test
# added to the target runs in exactly one share with no change here.
set -euo pipefail
package=$1 target=$2 k=$3 n=$4
tests=$(cargo test -q -p "$package" --test "$target" -- --list --format terse | sed -n 's/: test$//p' | LC_ALL=C sort)
[ -n "$tests" ] || { echo "test-shard.sh: $target lists no test" >&2; exit 1; }
share=$(printf '%s\n' "$tests" | awk -v k="$k" -v n="$n" '(NR - 1) % n == k - 1')
[ -n "$share" ] || { echo "test-shard.sh: share $k of $n of $target holds no test" >&2; exit 1; }
echo "share $k of $n of $target: $(printf '%s\n' "$share" | wc -l | tr -d ' ') of its $(printf '%s\n' "$tests" | wc -l | tr -d ' ') tests"
# shellcheck disable=SC2086
exec cargo test -p "$package" --test "$target" -- --exact $share
