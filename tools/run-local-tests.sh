#!/usr/bin/env bash
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
project=${CAMPFIRE_TEST_PROJECT_DIRECTORY:-$repo}
test "$(git -C "$project" rev-parse --path-format=absolute --git-common-dir)" = "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)"
cd "$project"
project=$(pwd -P)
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
test_listing=$(mktemp)
test_output=$(mktemp)
trap 'rm -f -- "$build_output" "$test_listing" "$test_output"' EXIT

print_duration() {
    local elapsed=$(( $(date +%s%N) - $2 ))
    printf '%sSeconds=%d.%03d\n' "$1" "$((elapsed / 1000000000))" "$(((elapsed % 1000000000) / 1000000))"
}

# Use the existing release cache for focused UI/platform regressions as on Windows.
package=${CAMPFIRE_TEST_PACKAGE:-campfire}
case "$package" in
    campfire) target_kind=test; target_name=slot; target_args=(--test slot) ;;
    campfire-presentation|campfire-platform|campfire-application|campfire-infrastructure|\
    campfire-domain|campfire-session|campfire-networking|campfire-media|campfire-audio|\
    campfire-updater|campfire-rnnoise|campfire-deepfilter|campfire-libdf-runtime|campfire-noise-comparison)
        target_kind=lib; target_name=${package//-/_}; target_args=(--lib) ;;
    *) echo "Unsupported local test package: $package" >&2; exit 2 ;;
esac
case ${CAMPFIRE_TEST_SUITE:-quick} in
    quick|full) ;;
    *) echo "CAMPFIRE_TEST_SUITE must be quick or full" >&2; exit 2 ;;
esac
expected_tests=0
if [[ "$package" == campfire && $# == 0 && ${CAMPFIRE_TEST_SUITE:-quick} == quick ]]; then
    quick_names=$(python3 - "$project/tools/quick-tests.json" <<'PYTHON'
import json
import re
import sys

with open(sys.argv[1], encoding="utf-8-sig") as manifest:
    tests = json.load(manifest).get("tests")
if not isinstance(tests, list) or not tests or any(
    not isinstance(name, str) or not re.fullmatch(r"\w+(?:::\w+)+", name)
    for name in tests
):
    raise SystemExit("The quick suite must contain full libtest names")
if len(set(tests)) != len(tests):
    raise SystemExit("The quick suite contains duplicate test names")
print("\n".join(tests))
PYTHON
    )
    mapfile -t quick_tests <<< "$quick_names"
    expected_tests=${#quick_tests[@]}
    set -- "${quick_tests[@]}" --exact
    printf 'Suite: quick (%d tests)\n' "$expected_tests"
fi
profile_args=()
case ${CAMPFIRE_TEST_BUILD_PROFILE:-debug} in
    debug) ;;
    release)
        profile_args=(--release)
        CARGO_ENCODED_RUSTFLAGS=$(python3 "$repo/tools/linux-release/build_paths.py" flags)
        export CARGO_ENCODED_RUSTFLAGS
        ;;
    *) echo "CAMPFIRE_TEST_BUILD_PROFILE must be debug or release" >&2; exit 2 ;;
esac
build_started=$(date +%s%N)
if ! cargo test --locked --no-run --package "$package" "${target_args[@]}" "${profile_args[@]}" --message-format=json > "$build_output"; then
    print_duration Build "$build_started"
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
print_duration Build "$build_started"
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
if (( expected_tests > 0 )); then
    "$slot/CampfireTests" --list > "$test_listing"
    python3 - "$test_listing" "${quick_tests[@]}" <<'PYTHON'
import sys

with open(sys.argv[1], encoding="utf-8") as listing:
    available = {line.removesuffix(": test\n") for line in listing if line.endswith(": test\n")}
missing = set(sys.argv[2:]) - available
if missing:
    raise SystemExit("Quick tests absent from the copied executable: " + ", ".join(sorted(missing)))
PYTHON
fi

run_started=$(date +%s%N)
run_status=0
"$slot/CampfireTests" "$@" 2>&1 | tee "$test_output" || run_status=$?
print_duration Run "$run_started"
if (( run_status != 0 )); then
    exit "$run_status"
fi
for argument in "$@"; do
    # Listing is an inspection command, not a successful test verification.
    if [[ "$argument" == --list ]]; then
        exit 0
    fi
done
python3 - "$test_output" "$expected_tests" <<'PYTHON'
import re
import sys

with open(sys.argv[1], encoding="utf-8") as output:
    results = re.findall(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored;", output.read())
if len(results) != 1:
    raise SystemExit("Expected one successful libtest result")
passed, ignored = map(int, results[0])
if passed == 0:
    raise SystemExit("No test executed; this is not a successful verification")
expected = int(sys.argv[2])
if expected and (passed != expected or ignored):
    raise SystemExit(f"Quick suite expected {expected} passed and 0 ignored; got {passed} passed and {ignored} ignored")
PYTHON
