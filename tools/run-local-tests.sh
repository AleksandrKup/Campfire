#!/usr/bin/env bash
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
project=${CAMPFIRE_TEST_PROJECT_DIRECTORY:-$repo}
test "$(git -C "$project" rev-parse --path-format=absolute --git-common-dir)" = "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)"
cd "$project"
fixture_root=${CAMPFIRE_TEST_RUNNER_ROOT:-$repo/target/ui-fixtures}
case ${CAMPFIRE_TEST_SLOT:-1} in
    1|2) slot="$fixture_root/slot-${CAMPFIRE_TEST_SLOT:-1}" ;;
    *) echo "CAMPFIRE_TEST_SLOT must be 1 or 2" >&2; exit 2 ;;
esac
mkdir -p "$slot"
export CAMPFIRE_TEST_RUNNER_ROOT
CAMPFIRE_TEST_RUNNER_ROOT=$(cd "$fixture_root" && pwd -P)

exec 9>"$slot/.runner.lock"
flock -n 9
build_output=$(mktemp)
trap 'rm -f -- "$build_output"' EXIT
# Use the existing release cache for focused UI/platform regressions as on Windows.
package=${CAMPFIRE_TEST_PACKAGE:-campfire}
case "$package" in
    campfire) target_kind=test; target_name=slot; target_args=(--test slot) ;;
    campfire-presentation|campfire-platform|campfire-application|campfire-rnnoise|campfire-deepfilter|campfire-noise-comparison)
        target_kind=lib; target_name=${package//-/_}; target_args=(--lib) ;;
    *) echo "Unsupported local test package: $package" >&2; exit 2 ;;
esac
profile_args=()
case ${CAMPFIRE_TEST_BUILD_PROFILE:-debug} in
    debug) ;;
    release) profile_args=(--release) ;;
    *) echo "CAMPFIRE_TEST_BUILD_PROFILE must be debug or release" >&2; exit 2 ;;
esac
if ! cargo test --locked --no-run --package "$package" "${target_args[@]}" "${profile_args[@]}" --message-format=json > "$build_output"; then
    python3 - "$build_output" <<'PYTHON'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as messages:
    for line in messages:
        message = json.loads(line)
        if message.get("reason") == "compiler-message":
            diagnostic = message["message"].get("rendered")
            if diagnostic:
                print(diagnostic, file=sys.stderr, end="")
PYTHON
    exit 1
fi
executable=$(python3 - "$build_output" "$target_kind" "$target_name" <<'PYTHON'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as messages:
    executables = [
        message["executable"]
        for line in messages
        if (message := json.loads(line)).get("reason") == "compiler-artifact"
        and message["target"]["kind"] == [sys.argv[2]]
        and message["target"]["name"] == sys.argv[3]
        and message["profile"]["test"]
        and message.get("executable")
    ]
if len(executables) != 1:
    raise SystemExit("Expected exactly one Campfire test executable")
print(executables[0])
PYTHON
)
install -m 0700 -- "$executable" "$slot/CampfireTests"
export CAMPFIRE_TEST_PROFILE=${CAMPFIRE_TEST_PROFILE:-local}
"$slot/CampfireTests" "$@"
