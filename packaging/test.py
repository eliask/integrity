"""Prove offline that packaging/build.py turns a text-inspect binary into a wheel and npm packages
that install and run it unchanged.

    uv run --offline --no-project python -I packaging/test.py target/debug/text-inspect

The binary is labelled with this machine's release target, so its packages install here. The
script archives it as release.yml does, builds the packages twice (they must be byte-identical,
and build.py checks the executable in each against the binary), then runs `text-inspect
--version` through `uvx --from WHEEL` and through `npx` from the npm tarballs, with install
scripts off and no registry, and requires the binary's own output.
"""

import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "packaging/build.py"
HOST_TARGETS = {
    ("Linux", "x86_64"): "x86_64-unknown-linux-musl",
    ("Linux", "aarch64"): "aarch64-unknown-linux-musl",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
    ("Darwin", "arm64"): "aarch64-apple-darwin",
}


def run(command, **kwargs) -> str:
    done = subprocess.run(command, capture_output=True, text=True, **kwargs)
    if done.returncode != 0:
        sys.exit(f"{' '.join(map(str, command))} failed ({done.returncode}):\n{done.stdout}\n{done.stderr}")
    return done.stdout


def check_builds(builds: list[dict[str, bytes]]) -> None:
    if builds[0] != builds[1]:
        sys.exit("two builds of the same archive differ")


def check_command_output(name: str, output: str, expected: str) -> None:
    if output != expected:
        sys.exit(f"{name} printed {output!r}, the binary {expected!r}")


def self_test() -> None:
    def require_exit(fn, needle: str, case: str) -> None:
        try:
            fn()
        except SystemExit as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected SystemExit containing {needle!r}")

    check_builds([{"a": b"1"}, {"a": b"1"}])
    require_exit(
        lambda: check_builds([{"a": b"1"}, {"a": b"2"}]),
        "two builds of the same archive differ",
        "reproducibility mismatch",
    )
    check_command_output("uvx", "ok\n", "ok\n")
    require_exit(
        lambda: check_command_output("uvx", "wrong\n", "right\n"),
        "printed",
        "output mismatch",
    )
    print("packaging/test.py self-test passed.")


def main(binary: Path) -> None:
    for tool in ("uvx", "npx"):
        if shutil.which(tool) is None:
            sys.exit(f"{tool} is required to run the packages")
    target = HOST_TARGETS.get((platform.system(), platform.machine()))
    if target is None:
        sys.exit(f"no release target for {platform.system()} {platform.machine()}")
    expected = run([str(binary), "--version"])
    version = expected.split()[1]
    with tempfile.TemporaryDirectory(prefix="text-inspect-packaging-") as scratch:
        work = Path(scratch)
        archive = work / f"text-inspect-v{version}-{target}.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(binary, "text-inspect")
            tar.add(ROOT / "LICENSE", "LICENSE")
        builds = []
        for name in ("first", "second"):
            out = work / name
            run([sys.executable, "-I", str(BUILD), "platform", str(archive), str(out)])
            run([sys.executable, "-I", str(BUILD), "main", version, str(out)])
            builds.append({path.name: path.read_bytes() for path in out.iterdir()})
        check_builds(builds)
        dist = work / "first"
        wheel = next(dist.glob("*.whl"))
        npm = sorted(str(path) for path in dist.glob("*.tgz"))

        env = {key: value for key, value in os.environ.items() if not key.startswith(("UV_", "npm_", "NPM_", "NODE_"))}
        env.update(
            UV_CACHE_DIR=str(work / "uv-cache"),
            UV_TOOL_DIR=str(work / "uv-tools"),
            UV_TOOL_BIN_DIR=str(work / "uv-bin"),
            UV_OFFLINE="1",
            UV_PYTHON_DOWNLOADS="never",
            npm_config_cache=str(work / "npm-cache"),
            npm_config_userconfig=str(work / "npmrc"),
            npm_config_registry="http://127.0.0.1:9/",  # nothing listens: no registry is reached
            npm_config_offline="true",
            npm_config_ignore_scripts="true",
            npm_config_audit="false",
            npm_config_fund="false",
            npm_config_update_notifier="false",
        )
        (work / "npmrc").write_text("")
        (work / "npx").mkdir()
        checks = {
            "uvx": ["uvx", "--from", str(wheel), "text-inspect", "--version"],
            "npx": ["npx", "--yes", *[arg for path in npm for arg in ("--package", path)], "--", "text-inspect", "--version"],
        }
        for name, command in checks.items():
            output = run(command, cwd=work / "npx", env=env)
            check_command_output(name, output, expected)
            print(f"{name}: {output.strip()}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif len(sys.argv) == 2:
        main(Path(sys.argv[1]).resolve())
    else:
        sys.exit(__doc__)
