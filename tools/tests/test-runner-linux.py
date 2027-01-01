#!/usr/bin/env python3
"""Exercise the Linux runner with fake Cargo/libtest commands, without compiling."""

import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile


def executable(path, source):
    path.write_text(source, encoding="utf-8")
    path.chmod(0o700)


def check_release_paths(tools, root):
    helper = runpy.run_path(str(tools / "linux-release/build_paths.py"))
    stage = root / "portable"
    stage.mkdir()
    payload = stage / "Campfire"
    payload.write_bytes(b"src/sources/channel.rs\0https://docs.rs/crate/example/1/source/Cargo.toml")
    checkout = root / "shared target" / "checkout"
    metadata = {"workspace_root": checkout, "target_directory": checkout.parent}
    environment = {"HOME": root, "OUT_DIR": checkout / "gen", "RUSTFLAGS": "--cfg=fixture"}
    paths = helper["build_paths"](metadata, environment)
    flags = helper["encoded_flags"](paths, environment).split("\x1f")
    assert flags[0] == "--cfg=fixture"
    assert flags.index(f"--remap-path-prefix={checkout.parent}=target") < flags.index(
        f"--remap-path-prefix={checkout}=campfire"
    )
    markers = [*paths, "/source"]
    verify = helper["verify_package"]
    verify(stage, markers)
    manifest = stage / "Campfire.manifest.json"
    for data in (
        str(checkout).encode(),
        json.dumps(str(environment["OUT_DIR"])).encode(),
        b"\0" + "/source/apps/desktop".encode("utf-16le"),
        b"/home/fixture/.cargo/registry",
    ):
        manifest.write_bytes(data)
        try:
            verify(stage, markers)
        except ValueError as error:
            assert manifest.name in str(error)
        else:
            raise AssertionError("Package path guard missed a build directory")


def main():
    tools = Path(__file__).resolve().parents[1]
    names = json.loads((tools / "quick-tests.json").read_text(encoding="utf-8-sig"))["tests"]
    with tempfile.TemporaryDirectory(prefix="campfire-runner-model-") as temporary:
        root = Path(temporary)
        check_release_paths(tools, root)
        (root / "tools").mkdir()
        commands = root / "commands"
        commands.mkdir()
        scratch = root / "temporary-output"
        scratch.mkdir()
        shutil.copyfile(tools / "run-local-tests.sh", root / "tools/run-local-tests.sh")
        (root / "tools/linux-release").mkdir()
        for script in ("build_paths.py", "opus-diagnostics.cmake"):
            shutil.copyfile(tools / "linux-release" / script, root / "tools/linux-release" / script)
        shutil.copyfile(tools / "quick-tests.json", root / "tools/quick-tests.json")
        relative_project = root / "relative-project"
        (relative_project / "tools").mkdir(parents=True)
        shutil.copyfile(tools / "quick-tests.json", relative_project / "tools/quick-tests.json")
        executable(commands / "git", "#!/usr/bin/env bash\nprintf '%s/.git\\n' \"$MODEL_ROOT\"\n")
        executable(commands / "cargo", '''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
root = Path(os.environ["MODEL_ROOT"])
arguments = sys.argv[1:]
if arguments[0] == "metadata":
    print(json.dumps({"workspace_root": str(root), "target_directory": str(root / "target")}))
    sys.exit(0)
if "--release" in arguments:
    expected = os.environ.get("MODEL_TOOLCHAIN", root / "tools/linux-release/opus-diagnostics.cmake")
    assert Path(os.environ["CMAKE_TOOLCHAIN_FILE"]) == Path(expected)
    flags = os.environ["CARGO_ENCODED_RUSTFLAGS"].split(chr(31))
    assert flags[0] == "--cfg=fixture"
    assert flags.index(f"--remap-path-prefix={root}=campfire") < flags.index(
        f"--remap-path-prefix={root / 'target'}=target"
    )
with (root / "calls.jsonl").open("a") as calls:
    calls.write(json.dumps({"cargo": arguments}) + "\\n")
assert "--no-run" in arguments and "--locked" in arguments
package = arguments[arguments.index("--package") + 1]
print(json.dumps({"reason": "compiler-artifact", "target": {
    "kind": ["test" if package == "campfire" else "lib"],
    "name": "slot" if package == "campfire" else package.replace("-", "_")},
    "profile": {"test": True}, "executable": str(root / "fake-libtest")}))
''')
        executable(root / "fake-libtest", '''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
root = Path(os.environ["MODEL_ROOT"])
arguments = sys.argv[1:]
with (root / "calls.jsonl").open("a") as calls:
    calls.write(json.dumps({"libtest": arguments, "path": sys.argv[0]}) + "\\n")
names = json.loads((root / "tools/quick-tests.json").read_text(encoding="utf-8-sig"))["tests"]
available = names + ["extra::ordinary_test"]
mode = os.environ.get("MODEL_MODE", "normal")
if "--list" in arguments:
    for name in available:
        if mode != "missing" or name != names[-1]:
            print(name + ": test")
    sys.exit(0)
filters = [argument for argument in arguments if not argument.startswith("--")]
selected = [name for name in available if not filters or any(
    name == query if "--exact" in arguments else query in name for query in filters)]
passed = len(selected) + (1 if mode == "wrong-count" else 0)
ignored = 1 if mode == "ignored" else 0
if mode == "failure":
    print("test result: FAILED. 0 passed; 1 failed; 0 ignored;")
    sys.exit(13)
print(f"test result: ok. {passed} passed; 0 failed; {ignored} ignored; 0 measured; 0 filtered out;")
''')
        environment = {key: value for key, value in os.environ.items()
                       if not key.startswith("CAMPFIRE_TEST_") and key != "CMAKE_TOOLCHAIN_FILE"}
        environment.update({
            "PATH": str(commands) + os.pathsep + os.environ["PATH"],
            "MODEL_ROOT": str(root),
            "TMPDIR": str(scratch),
            "CAMPFIRE_TEST_RUNNER_ROOT": str(root / "slots"),
            "CAMPFIRE_TEST_SLOT": "2",
        })

        def run(arguments=(), *, success=True, **changes):
            calls_path = root / "calls.jsonl"
            calls_path.unlink(missing_ok=True)
            result = subprocess.run(
                ["bash", str(root / "tools/run-local-tests.sh"), *arguments],
                cwd=root, env=environment | changes, capture_output=True, text=True, timeout=15,
            )
            assert (result.returncode == 0) == success, result.stdout + result.stderr
            assert not list(scratch.iterdir()), "Runner left temporary output files"
            calls = [json.loads(line) for line in calls_path.read_text().splitlines()] if calls_path.exists() else []
            if any("cargo" in call for call in calls):
                assert sum("cargo" in call for call in calls) == 1, calls
                assert "BuildSeconds=" in result.stdout, result.stdout
            libtest = [call for call in calls if "libtest" in call]
            for call in libtest:
                assert Path(call["path"]) == root / "slots/slot-2/CampfireTests", call
            if libtest and libtest[-1]["libtest"] != ["--list"]:
                assert "RunSeconds=" in result.stdout, result.stdout
            return result, libtest

        _, calls = run()
        assert [call["libtest"] for call in calls] == [["--list"], names + ["--exact"]]
        _, calls = run(CAMPFIRE_TEST_PROJECT_DIRECTORY="relative-project")
        assert [call["libtest"] for call in calls] == [["--list"], names + ["--exact"]]
        _, calls = run(CAMPFIRE_TEST_SUITE="full")
        assert [call["libtest"] for call in calls] == [[]]
        _, calls = run(CAMPFIRE_TEST_BUILD_PROFILE="release", CARGO_ENCODED_RUSTFLAGS="--cfg=fixture")
        assert [call["libtest"] for call in calls] == [["--list"], names + ["--exact"]]
        toolchain = str(root / "custom toolchain.cmake")
        _, calls = run(CAMPFIRE_TEST_BUILD_PROFILE="release", CARGO_ENCODED_RUSTFLAGS="--cfg=fixture",
                       CMAKE_TOOLCHAIN_FILE=toolchain, MODEL_TOOLCHAIN=toolchain)
        assert [call["libtest"] for call in calls] == [["--list"], names + ["--exact"]]
        arguments = [names[0], "--exact"]
        _, calls = run(arguments, CAMPFIRE_TEST_SUITE="quick")
        assert [call["libtest"] for call in calls] == [arguments]
        _, calls = run(CAMPFIRE_TEST_PACKAGE="campfire-application")
        assert [call["libtest"] for call in calls] == [[]]
        _, calls = run(success=False, MODEL_MODE="missing")
        assert [call["libtest"] for call in calls] == [["--list"]]
        run(success=False, MODEL_MODE="wrong-count")
        run(success=False, MODEL_MODE="ignored")
        result, _ = run(success=False, MODEL_MODE="failure")
        assert result.returncode == 13
        run(["does_not_exist", "--exact"], success=False)
        run(["--list"])
        _, calls = run(success=False, CAMPFIRE_TEST_SUITE="typo")
        assert not calls
        _, calls = run(success=False, CAMPFIRE_TEST_SLOT="3")
        assert not calls
        assert not (root / "slots/slot-3").exists()
        print("Linux runner: 15 model scenarios passed; no compilation or native test executable")


if __name__ == "__main__":
    main()
