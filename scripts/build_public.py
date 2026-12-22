"""Build a public Windows release from source, without consulting a game or staged profile."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "tools"))
import pack_six_mods as pack
from setup_mods import BASE_FILES, CATALOG, DATA, GAME, LOGOS_SHA256

TARGET = "x86_64-pc-windows-msvc"
MOD_MANIFEST = "vodka-mod.json"
LOGOS_TOOL = "tools/six-logos.exe"
CATALOG_TOOL = "tools/six-catalog.exe"
LINUX_TOOL = "tools/six-catalog"
LINUX_LOGOS_TOOL = "tools/six-logos"
LINUX_TOOLS = (LINUX_TOOL, LINUX_LOGOS_TOOL)
# These describe the generated files independently of the ZIP and tool builds.
# Bump dataVersion for changed output semantics and dataFormat for a changed
# reader contract. Coordinate changes with the launcher's reviewed recipes.
CATALOG_DATA_VERSION, CATALOG_DATA_FORMAT = "1.0.0", 1
LOGOS_DATA_VERSION, LOGOS_DATA_FORMAT = "1.7.0", 1
LINUX = "x86_64-unknown-linux-musl"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-(?:beta|rc)\.{NUMBER})?")
PLUGINS = ("activities", "coop", "districts", "gps", "interiors", "properties",
           "robberies", "story", "vehicles")
BINARIES = {
    "mods/six_core.dll": "six_core.dll",
    LOGOS_TOOL: "six-logos.exe",
    CATALOG_TOOL: "six-catalog.exe",
    "tools/six_coop_server.exe": "six_coop_server.exe",
    **{f"optional/six_{p}.asi": f"six_{p}.dll" for p in PLUGINS},
}
STATIC = {
    "LICENSE.txt": "LICENSE",
    "tools/setup_mods.py": "tools/setup_mods.py",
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


def windows_binary(path, data):
    offset = int.from_bytes(data[60:64], "little")
    if (data[:2] != b"MZ" or offset < 64 or data[offset:offset+6] != b"PE\0\0\x64\x86"
            or data[offset+24:offset+26] != b"\x0b\x02"
            or bool(int.from_bytes(data[offset+22:offset+24], "little") & 0x2000) != (path.suffix == ".dll")):
        raise ValueError(f"Unexpected Windows x64 binary: {path.name}")
    return check_paths(path, data)


def linux_binary(path, data):
    if (len(data) < 64 or data[:7] != b"\x7fELF\x02\x01\x01"
            or data[16:18] not in (b"\x02\0", b"\x03\0") or data[18:20] != b"\x3e\0"):
        raise ValueError(f"Unexpected Linux x64 executable: {path.name}")
    return check_paths(path, data)


def check_paths(path, data):
    lowered = data.lower()
    for root in (ROOT, Path.home(), Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))):
        for text in {str(root), root.as_posix()}:
            if any(text.lower().encode(enc) in lowered for enc in ("utf-8", "utf-16le")):
                raise ValueError(f"Local build path in {path.name}")
    return data


def payload(build, version, revision):
    files = {name: windows_binary(build / src, (build / src).read_bytes()) for name, src in BINARIES.items()}
    for name in LINUX_TOOLS:
        path = build.parents[1] / LINUX / "release" / Path(name).name
        files[name] = linux_binary(path, path.read_bytes())
    for name, src in STATIC.items():
        path = ROOT / src
        if path.resolve() != path.absolute() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing or linked package input: {src}")
        files[name] = path.read_bytes()
    guide = (ROOT / "docs/installation.md").read_text("utf-8")
    files[pack.README] = f"Six Mods {version} | Windows x64 | Game {GAME}\nSource {revision}\n\n{guide}".encode()
    return files


def interior_catalog(hashes):
    folder, filename = CATALOG.rsplit("/", 1)
    return {
        "id": "catalog", "name": "Interior catalog",
        "dataVersion": CATALOG_DATA_VERSION, "dataFormat": CATALOG_DATA_FORMAT,
        "estimatedOutputBytes": 10000000,
        "inputs": [],
        "prepare": [
            {"type": "interior-catalog", "path": CATALOG_TOOL, "sha256": hashes[CATALOG_TOOL],
             "linuxPath": LINUX_TOOL, "linuxSha256": hashes[LINUX_TOOL]},
        ],
        "install": {"to": DATA + folder + "/", "files": [filename]},
    }


def mod_manifest(version, archive_hash, hashes):
    # Preserve the launcher's reviewed v1.7 recipe. The executable and package
    # pins come from this exact build, never from a runtime or a reference ZIP.
    logos = {
        "id": "real-car-logos", "name": "Real Car Logos", "optional": True,
        "dataVersion": LOGOS_DATA_VERSION, "dataFormat": LOGOS_DATA_FORMAT,
        "estimatedOutputBytes": 3309232301,
        "inputs": [
            {"id": "logos", "version": "1.7",
             "url": "https://github.com/robin00795/gta6-real-car-logos/releases/download/v1.7/Vrais-Logos-Voitures-1.7.zip",
             "bytes": 318848170, "sha256": LOGOS_SHA256},
            {"id": "names", "version": "1.7", "optional": True,
             "url": "https://raw.githubusercontent.com/robin00795/gta6-real-car-logos/v1.7/docs/VEHICLES.md",
             "bytes": 7510, "sha256": "ab03a5960abc88af63f8992c4b61cea43d385d443bff4b76dc694e871ab0c4d3",
             "requiredOutputs": ["vehicle-assets/models.json"]},
        ],
        "prepare": [
            {"type": "package-tool", "platform": "windows-x86_64", "path": LOGOS_TOOL,
             "sha256": hashes[LOGOS_TOOL],
             "linuxPath": LINUX_LOGOS_TOOL, "linuxSha256": hashes[LINUX_LOGOS_TOOL],
             "args": [{"literal": "--offline"}, {"input": "logos"}, {"path": "gameDir"},
                      {"path": "newOutputDir"}, {"input": "names", "omitIfAbsent": True}]},
            {"type": "copy-zip-member", "input": "logos", "member": "Vrais-Logos-Voitures-1.7/CREDITS.txt",
             "to": "real-car-logos-credits.txt"},
        ],
        "install": {
            "to": DATA, "files": ["vehicle-textures.six", "real-car-logos-credits.txt"],
            "directories": ["vehicle-assets/"],
            "required": ["vehicle-assets/catalog.json", "vehicle-assets/labels.json",
                         "vehicle-assets/tables.json", "vehicle-assets/vehicles_cars_sport.zmt"],
            "cache": ["vehicle-assets/stream/"],
        },
    }
    return {
        "schema": 1, "id": "six-mods", "version": version, "gameBuild": GAME,
        "package": {"file": pack.SIX, "sha256": archive_hash},
        "components": [
            {"id": "core", "name": "Six Core",
             "install": [{"from": path, "to": path} for path in sorted(BASE_FILES)]},
            {"id": "vehicles", "name": "Six Vehicles", "requires": ["core"],
             "install": [{"from": "optional/six_vehicles.asi", "to": "mods/six_vehicles.asi"}],
             "features": [logos]},
            {"id": "interiors", "name": "Six Interiors", "requires": ["core"],
             "install": [{"from": "optional/six_interiors.asi", "to": "mods/six_interiors.asi"}],
             "features": [interior_catalog(hashes)]},
        ],
    }


def check_unsigned(output):
    signature = output / (MOD_MANIFEST + ".sig")
    if signature.exists() or signature.is_symlink():
        raise ValueError("A signed manifest may be present. Keep signed packages in a separate folder.")


def write_mod_manifest(output, version):
    """Reproduce the unsigned sidecar from the final ZIP without extracting it."""
    check_unsigned(output)
    expected = set(BINARIES) | set(STATIC) | {pack.README, *LINUX_TOOLS}
    limit = 256 * 1024 * 1024
    with (output / pack.SIX).open("rb") as stream:
        if os.fstat(stream.fileno()).st_size > limit:
            raise ValueError("ZIP exceeds launcher size limit")
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
        if (output / pack.SUMS).read_bytes() != pack.manifest({pack.SIX: sha}):
            raise ValueError("Public ZIP checksum mismatch")
        stream.seek(0)
        with zipfile.ZipFile(stream) as z:
            if sorted(z.namelist()) != sorted(expected | {pack.SUMS}):
                raise ValueError("Unexpected public ZIP inventory")
            if sum(i.file_size for i in z.infolist()) > limit or any(i.file_size == 0 for i in z.infolist()):
                raise ValueError("Empty or oversized package contents")
            hashes = {}
            for name in expected:
                data = z.read(name)
                if name in LINUX_TOOLS:
                    linux_binary(Path(name), data)
                elif name in BINARIES:
                    windows_binary(Path(BINARIES[name]), data)
                hashes[name] = pack.digest(data)
            if z.read(pack.SUMS) != pack.manifest(hashes):
                raise ValueError("Public ZIP member checksum mismatch")
            header = f"Six Mods {version} | Windows x64 | Game {GAME}\n".encode()
            if not z.read(pack.README).startswith(header):
                raise ValueError("ZIP and checkout versions differ")

    manifest = mod_manifest(version, sha, hashes)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        path = Path(temp) / MOD_MANIFEST
        path.write_bytes((json.dumps(manifest, indent=2) + "\n").encode("utf-8"))
        path.replace(output / MOD_MANIFEST)
    print(f"Unsigned manifest: {output / MOD_MANIFEST}")


def build(output, version, revision, notes):
    # A new Cargo target directory prevents a stale plugin or tool from being selected.
    check_unsigned(output)
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        flags = [f"--remap-path-prefix={Path.home()}=/user",
                 f"--remap-path-prefix={ROOT}=/six-mods"]
        env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags),
                   CARGO_PROFILE_RELEASE_DEBUG="0", CARGO_PROFILE_RELEASE_STRIP="debuginfo")
        subprocess.run(["cargo", "build", "--locked", "--workspace", "--release",
                        "--target", TARGET, "--target-dir", temp], env=env, cwd=ROOT, check=True)
        # Rust's bundled linker and the self-contained musl target need no Linux SDK.
        subprocess.run(["cargo", "build", "--locked", "-p", "six-catalog", "-p", "six-vehicles",
                        "--bin", "six-catalog", "--bin", "six-logos", "--release",
                        "--target", LINUX, "--target-dir", temp],
                       env=dict(env, CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="rust-lld"),
                       cwd=ROOT, check=True)
        files = payload(Path(temp) / TARGET / "release", version, revision)
    sha = pack.write_archive(output / pack.SIX, sorted(files.items()), 9)
    (output / pack.SUMS).write_bytes(pack.manifest({pack.SIX: sha}))
    write_mod_manifest(output, version)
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
    parser.add_argument("--manifest-only", type=Path, metavar="FOLDER",
                        help="generate an unsigned manifest beside a matching public ZIP and checksum")
    args = parser.parse_args()
    if (args.tag is None) != (args.event_sha is None):
        parser.error("--tag and --event-sha must be supplied together")
    version, notes = release_info()
    if args.manifest_only is not None:
        if args.tag is not None:
            parser.error("--manifest-only cannot be combined with a tag build")
        write_mod_manifest(args.manifest_only, version)
        return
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
