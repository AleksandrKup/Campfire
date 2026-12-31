#!/usr/bin/env bash
set -euo pipefail

version_tag=${1:?Expected version tag}
revision=${2:?Expected Git revision}
output=${3:?Expected output directory}
platform=${CAMPFIRE_RELEASE_PLATFORM:?Expected Linux release image}
case "$platform" in debian-13|alt-p11|centos-stream-10|ubuntu-24.04) ;; *) exit 2 ;; esac
[[ "$version_tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$revision" =~ ^[0-9a-f]{40}$ ]]
test "$(git rev-parse HEAD)" = "$revision"
test -z "$(git status --porcelain --untracked-files=no)"
test "$(rustc --version | cut -d ' ' -f 2)" = "$(cat tools/rust-version.txt)"

paths=tools/linux-release/build_paths.py
target_dir=$(python3 "$paths" target)
release_flags=$(python3 "$paths" flags)
CARGO_ENCODED_RUSTFLAGS="$release_flags" cargo build --locked --release --package campfire --bin campfire
target="$target_dir/release/campfire"
ldd "$target" | tee /tmp/campfire-release-libraries
if grep -q 'not found' /tmp/campfire-release-libraries; then
    echo "Campfire has missing shared libraries" >&2
    exit 1
fi

stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
name="Campfire-$version_tag-$platform-x64"
install -d "$stage/$name" "$output"
install -m 0755 "$target" "$stage/$name/Campfire"
"$stage/$name/Campfire" --build-info > "$stage/build.json"
python3 - "$stage/$name" "$stage/build.json" "$platform" "${version_tag#v}" "$revision" <<'PYTHON'
import hashlib
import json
from pathlib import Path
import sys

folder, build_file, platform, version, revision = sys.argv[1:]
folder = Path(folder)
executable = folder / "Campfire"
with open(build_file, encoding="utf-8") as source:
    build = json.load(source)
expected = {
    "schema_version": 1,
    "version": version,
    "git_revision": revision,
    "modified_checkout": False,
    "target": "x86_64-unknown-linux-gnu",
    "profile": "release",
}
for field, value in expected.items():
    if build.get(field) != value:
        raise SystemExit(f"Invalid build field {field}")
with executable.open("rb") as source:
    digest = hashlib.file_digest(source, "sha256").hexdigest()
manifest = {
    "schema_version": 1,
    "distribution": platform,
    "executable_sha256": digest,
    "executable_bytes": executable.stat().st_size,
    "build": build,
}
(folder / "Campfire.manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PYTHON
timestamp=$(git show -s --format=%ct "$revision")
if [[ "$platform" == ubuntu-24.04 ]]; then
    bash tools/linux-release/package-deb.sh "$stage/$name" "${version_tag#v}" "$timestamp" "$output"
    exit
fi
python3 "$paths" verify "$stage/$name"
tar --format=ustar --sort=name --mtime="@$timestamp" --owner=0 --group=0 --numeric-owner \
    -C "$stage" -cf - "$name" | gzip -n > "$output/$name.tar.gz"
