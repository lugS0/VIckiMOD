"""Build a public Windows release from source, without consulting a game or staged profile."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "tools"))
import pack_six_mods as pack
from setup_mods import BASE_FILES, DATA, GAME

TARGET = "x86_64-pc-windows-msvc"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-(?:beta|rc)\.{NUMBER})?")
PLUGINS = ("activities", "coop", "districts", "gps", "interiors", "properties",
           "robberies", "story", "vehicles")
BINARIES = {
    "mods/six_core.dll": "six_core.dll",
    "tools/six-logos.exe": "six-logos.exe",
    "tools/six_coop_server.exe": "six_coop_server.exe",
    **{f"optional/six_{p}.asi": f"six_{p}.dll" for p in PLUGINS},
}
STATIC = {
    "LICENSE.txt": "LICENSE",
    "tools/setup_mods.py": "tools/setup_mods.py",
    "tools/build_interior_catalog.py": "tools/build_interior_catalog.py",
    "catalog/placement_corrections.json": "catalog/placement_corrections.json",
    DATA + "feature-notices.txt": "docs/feature-notices.txt",
    **{p: p.removeprefix(DATA) for p in BASE_FILES if p.startswith(DATA + "catalog/")},
    **{p: "config/examples/" + Path(p).name.replace(".example", "")
       for p in BASE_FILES if p.endswith(".example.json")},
}


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def release_info():
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))
    version = manifest["workspace"]["package"]["version"]
    if not VERSION.fullmatch(version):
        raise ValueError("Expected X.Y.Z, X.Y.Z-beta.N or X.Y.Z-rc.N")
    changelog = (ROOT / "CHANGELOG.md").read_text("utf-8")
    first = re.split(r"(?m)^## ", changelog, maxsplit=2)
    if len(first) < 2 or first[1].partition("\n")[0].strip() != version:
        raise ValueError("First changelog version must match Cargo.toml")
    notes = first[1].partition("\n")[2].strip()
    if not notes:
        raise ValueError("Add release notes before tagging")
    return version, notes


def check_tag(tag, event, version):
    if tag != "v" + version or not re.fullmatch("[0-9a-f]{40}", event):
        raise ValueError("Unexpected release tag or event SHA")
    head = git("rev-parse", "HEAD")
    for ref in ("refs/tags/" + tag, event):
        if git("rev-parse", "--verify", ref + "^{commit}") != head:
            raise ValueError("Pushed ref, tag and checkout differ")
    git("merge-base", "--is-ancestor", head, "refs/remotes/origin/main")
    if git("status", "--porcelain", "--untracked-files=all"):
        raise ValueError("Release checkout is dirty")
    return head


def binary(path):
    data = path.read_bytes()
    offset = int.from_bytes(data[60:64], "little")
    if (data[:2] != b"MZ" or offset < 64 or data[offset:offset+6] != b"PE\0\0\x64\x86"
            or data[offset+24:offset+26] != b"\x0b\x02"
            or bool(int.from_bytes(data[offset+22:offset+24], "little") & 0x2000) != (path.suffix == ".dll")):
        raise ValueError(f"Unexpected Windows x64 binary: {path.name}")
    lowered = data.lower()
    for root in (ROOT, Path.home(), Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))):
        for text in {str(root), root.as_posix()}:
            if any(text.lower().encode(enc) in lowered for enc in ("utf-8", "utf-16le")):
                raise ValueError(f"Local build path in {path.name}")
    return data


def payload(build, version, revision):
    files = {name: binary(build / src) for name, src in BINARIES.items()}
    for name, src in STATIC.items():
        path = ROOT / src
        if path.resolve() != path.absolute() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing or linked package input: {src}")
        files[name] = path.read_bytes()
    guide = (ROOT / "docs/installation.md").read_text("utf-8")
    files[pack.README] = f"Six Mods {version} | Windows x64 | Game {GAME}\nSource {revision}\n\n{guide}".encode()
    return files


def build(output, version, revision, notes):
    # A new Cargo target directory prevents a stale plugin or tool from being selected.
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        flags = [f"--remap-path-prefix={Path.home()}=/user",
                 f"--remap-path-prefix={ROOT}=/six-mods"]
        env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags),
                   CARGO_PROFILE_RELEASE_DEBUG="0", CARGO_PROFILE_RELEASE_STRIP="debuginfo")
        subprocess.run(["cargo", "build", "--locked", "--workspace", "--release",
                        "--target", TARGET, "--target-dir", temp], env=env, cwd=ROOT, check=True)
        files = payload(Path(temp) / TARGET / "release", version, revision)
    sha = pack.write_archive(output / pack.SIX, sorted(files.items()), 9)
    (output / pack.SUMS).write_bytes(pack.manifest({pack.SIX: sha}))
    guide = f"https://github.com/lugS0/six-mods/blob/v{version}/docs/installation.md"
    (output / "release-notes.md").write_text(
        f"{notes}\n\nDownload **{pack.SIX}** and verify it against **{pack.SUMS}**. "
        f"Follow the [installation guide]({guide}) to select plugins and prepare local data. "
        "Six VODKA, game files, generated catalogs and vehicle packs are separate.\n", "utf-8")
    return sha


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", help="new release tag, paired with --event-sha")
    parser.add_argument("--event-sha")
    args = parser.parse_args()
    if (args.tag is None) != (args.event_sha is None):
        parser.error("--tag and --event-sha must be supplied together")
    version, notes = release_info()
    tagged = args.tag is not None
    if tagged:
        head = check_tag(args.tag, args.event_sha, version)
    else:
        head = git("rev-parse", "HEAD") + " (local preview)"
    (ROOT / "target").mkdir(exist_ok=True)
    output = ROOT / "dist" / ("public" if tagged else "preview")
    sha = build(output, version, head, notes)
    if tagged:
        if head != check_tag(args.tag, args.event_sha, version):
            raise ValueError("Release source changed during build")
        if "GITHUB_OUTPUT" in os.environ:
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
                print(f"commit={head}\nsha256={sha}", file=out)


if __name__ == "__main__":
    main()
