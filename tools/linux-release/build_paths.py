"""Share release path remapping between Cargo and the Linux package checks."""

import json
import mmap
import os
from pathlib import Path
import subprocess
import sys


def build_paths(metadata, environment):
    home = Path(environment.get("HOME") or Path.home())
    roots = {
        "builder": home,
        "cargo": environment.get("CARGO_HOME") or home / ".cargo",
        "rustup": environment.get("RUSTUP_HOME") or home / ".rustup",
        "campfire": metadata["workspace_root"],
        "target": metadata["target_directory"],
        "build": metadata.get("build_directory"),
        "generated": environment.get("OUT_DIR"),
    }
    paths = {}
    for label, root in roots.items():
        if not root:
            continue
        # Cargo can canonicalize symlinks before passing names to rustc.
        for path in (Path(root).absolute(), Path(root).resolve()):
            if path == path.parent:
                raise ValueError("A filesystem root cannot be remapped")
            paths.setdefault(str(path), label)
    return paths


def encoded_flags(paths, environment):
    encoded = environment.get("CARGO_ENCODED_RUSTFLAGS")
    flags = encoded.split("\x1f") if encoded else [
        flag for flag in environment.get("RUSTFLAGS", "").split(" ") if flag
    ]
    # rustc uses the last matching prefix, so nested paths must come last.
    for source in sorted(paths, key=len):
        flags.append(f"--remap-path-prefix={source}={paths[source]}")
    return "\x1f".join(flags)


def contains_root(data, marker, unit):
    index = data.find(marker)
    if not unit:
        return index >= 0
    # A top-level checkout such as /source is also a common URL segment
    # and a prefix of relative filenames such as src/sources/channel.rs.
    while index >= 0:
        end = index + len(marker)
        before = data[max(0, index - unit):index][:1]
        after = data[end:end + 1]
        if (not before or not (before.isalnum() or before in b"._/-")) and after in b"/\0\"' \t\n\r":
            return True
        index = data.find(marker, end)
    return False


def verify_package(directory, paths):
    # Check what is being packed, including generated manifests and notices.
    # An old cache may contain the home of a different builder.
    if not directory.is_dir():
        raise ValueError("Missing package staging directory")
    markers = {}
    for path in [*paths, "/home/", "/root/"]:
        top_level = path.startswith("/") and path.count("/") == 1
        for form in (path, json.dumps(path)[1:-1], json.dumps(path, ensure_ascii=False)[1:-1]):
            for encoding in ("utf-8", "utf-16le"):
                markers[form.encode(encoding)] = len("/".encode(encoding)) if top_level else 0
    for file in directory.rglob("*"):
        if file.is_file() and file.stat().st_size:
            with file.open("rb") as source:
                with mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as data:
                    if any(contains_root(data, marker, unit) for marker, unit in markers.items()):
                        raise ValueError(f"Absolute build path in {file.relative_to(directory)}")


def main(arguments):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]
    ))
    paths = build_paths(metadata, os.environ)
    if arguments == ["flags"]:
        print(encoded_flags(paths, os.environ))
    elif len(arguments) >= 2 and arguments[0] == "cargo":
        os.environ["CARGO_ENCODED_RUSTFLAGS"] = encoded_flags(paths, os.environ)
        toolchain = Path(__file__).resolve().with_name("opus-diagnostics.cmake")
        os.environ.setdefault("CMAKE_TOOLCHAIN_FILE", str(toolchain))
        os.execvp("cargo", arguments)
    elif arguments == ["target"]:
        print(metadata["target_directory"])
    elif len(arguments) == 2 and arguments[0] == "verify":
        verify_package(Path(arguments[1]), paths)
    else:
        raise SystemExit("Expected flags, cargo <args>, target, or verify <staging directory>")


if __name__ == "__main__":
    main(sys.argv[1:])
