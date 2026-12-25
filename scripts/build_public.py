"""Build a public Windows release from source, without consulting a game or staged profile."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "tools"))
import pack_vickimod as pack
from setup_mods import BASE_FILES, CATALOG, DATA, GAME, LOGOS_SHA256

TARGET = "x86_64-pc-windows-msvc"
MOD_MANIFEST = "vicki-mod.json"
INDEX = "vickimod-index.json"
NOTES = "release-notes.md"
PUBLISHER = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIc3t24dnu7kJFLfics3WJ7yzlMvMOn0xxIjqcqAyLJQ"
LIMIT = 256 * 1024 * 1024
LOGOS_TOOL = "tools/vickimod-logos.exe"
CATALOG_TOOL = "tools/vickimod-catalog.exe"
LINUX_TOOL = "tools/vickimod-catalog"
LINUX_LOGOS_TOOL = "tools/vickimod-logos"
LINUX_TOOLS = (LINUX_TOOL, LINUX_LOGOS_TOOL)
# These describe the generated files independently of the ZIP and tool builds.
# Bump dataVersion for changed output semantics and dataFormat for a changed
# reader contract. Coordinate changes with the launcher's reviewed recipes.
CATALOG_DATA_VERSION, CATALOG_DATA_FORMAT = "1.0.0", 1
LOGOS_DATA_VERSION, LOGOS_DATA_FORMAT = "1.9.0", 1
LINUX = "x86_64-unknown-linux-musl"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-(?:beta|rc)\.{NUMBER})?")
PLUGINS = ("activities", "coop", "districts", "gps", "interiors", "properties",
           "robberies", "story", "vehicles")
BINARIES = {
    "mods/vickimod_core.dll": "vickimod_core.dll",
    LOGOS_TOOL: "vickimod-logos.exe",
    CATALOG_TOOL: "vickimod-catalog.exe",
    "tools/vickimod_coop_server.exe": "vickimod_coop_server.exe",
    **{f"optional/vickimod_{p}.asi": f"vickimod_{p}.dll" for p in PLUGINS},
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


def verify_tag(tag):
    ref = "refs/tags/" + tag
    tag_id = git("rev-parse", "--verify", ref + "^{tag}")
    annotation = git("cat-file", "tag", tag_id)
    if (annotation.splitlines()[1:3] != ["type commit", f"tag {tag}"]
            or not annotation.endswith("-----END SSH SIGNATURE-----")):
        raise ValueError("Expected an SSH-signed annotated tag")
    with tempfile.TemporaryDirectory() as temp:
        allowed = Path(temp) / "allowed_signers"
        allowed.write_bytes(f'lugS0 namespaces="git" {PUBLISHER}\n'.encode())
        git("-c", f"gpg.ssh.allowedSignersFile={allowed}", "verify-tag", tag_id)
    return tag_id


def windows_binary(path, data):
    offset = int.from_bytes(data[60:64], "little")
    if (data[:2] != b"MZ" or offset < 64 or data[offset:offset+6] != b"PE\0\0\x64\x86"
            or data[offset+24:offset+26] != b"\x0b\x02"
            or bool(int.from_bytes(data[offset+22:offset+24], "little") & 0x2000) != (path.suffix == ".dll")):
        raise ValueError(f"Unexpected Windows x64 binary: {path.name}")
    return check_paths(path, pack.player_binary(data))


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
    files.update(static_files(version, revision))
    return files


def static_files(version, revision):
    files = {}
    for name, src in STATIC.items():
        path = ROOT / src
        if path.resolve() != path.absolute() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing or linked package input: {src}")
        files[name] = path.read_text("utf-8").encode()
    guide = (ROOT / "docs/installation.md").read_text("utf-8")
    files[pack.README] = f"VIckiMOD {version} | Windows x64 | Game {GAME}\nSource {revision}\n\n{guide}".encode()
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
    # Preserve the launcher's reviewed v1.9 recipe. The executable and package
    # pins come from this exact build, never from a runtime or a reference ZIP.
    logos = {
        "id": "real-car-logos", "name": "Real Car Logos", "optional": True,
        "dataVersion": LOGOS_DATA_VERSION, "dataFormat": LOGOS_DATA_FORMAT,
        "estimatedOutputBytes": 3373041627,
        "inputs": [
            {"id": "logos", "version": "1.9",
             "url": "https://github.com/robin00795/gta6-real-car-logos/releases/download/v1.9/Vrais-Logos-Voitures-1.9.zip",
             "bytes": 328522826, "sha256": LOGOS_SHA256},
            {"id": "names", "version": "1.9", "optional": True,
             "url": "https://raw.githubusercontent.com/robin00795/gta6-real-car-logos/v1.9/docs/VEHICLES.md",
             "bytes": 7510, "sha256": "ab03a5960abc88af63f8992c4b61cea43d385d443bff4b76dc694e871ab0c4d3",
             "requiredOutputs": ["vehicle-assets/models.json"]},
        ],
        "prepare": [
            {"type": "package-tool", "platform": "windows-x86_64", "path": LOGOS_TOOL,
             "sha256": hashes[LOGOS_TOOL],
             "linuxPath": LINUX_LOGOS_TOOL, "linuxSha256": hashes[LINUX_LOGOS_TOOL],
             "args": [{"literal": "--offline"}, {"input": "logos"}, {"path": "gameDir"},
                      {"path": "newOutputDir"}, {"input": "names", "omitIfAbsent": True}]},
            {"type": "copy-zip-member", "input": "logos", "member": "Vrais-Logos-Voitures-1.9/CREDITS.txt",
             "to": "real-car-logos-credits.txt"},
        ],
        "install": {
            "to": DATA, "files": ["vehicle-textures.vickimod", "real-car-logos-credits.txt"],
            "directories": ["vehicle-assets/"],
            "required": ["vehicle-assets/catalog.json", "vehicle-assets/labels.json",
                         "vehicle-assets/tables.json", "vehicle-assets/vehicles_cars_sport.zmt"],
            "cache": ["vehicle-assets/stream/"],
        },
    }
    return {
        "schema": 1, "id": "vickimod", "version": version, "gameBuild": GAME,
        "package": {"file": pack.VICKIMOD, "sha256": archive_hash},
        "components": [
            {"id": "core", "name": "VIckiMOD Core",
             "install": [{"from": path, "to": path} for path in sorted(BASE_FILES)]},
            {"id": "vehicles", "name": "VIckiMOD Vehicles", "requires": ["core"],
             "install": [{"from": "optional/vickimod_vehicles.asi", "to": "mods/vickimod_vehicles.asi"}],
             "features": [logos]},
            {"id": "interiors", "name": "VIckiMOD Interiors", "requires": ["core"],
             "install": [{"from": "optional/vickimod_interiors.asi", "to": "mods/vickimod_interiors.asi"}],
             "features": [interior_catalog(hashes)]},
        ],
    }


def check_unsigned(output):
    for name in (MOD_MANIFEST, INDEX):
        signature = output / (name + ".sig")
        if signature.exists() or signature.is_symlink():
            raise ValueError("A signed manifest may be present. Keep signed packages in a separate folder.")


def json_bytes(document):
    return (json.dumps(document, indent=2) + "\n").encode("utf-8")


def read_zip(path, expected, inventory=pack.SUMS):
    if path.stat().st_size > LIMIT:
        raise ValueError("ZIP exceeds launcher size limit")
    with zipfile.ZipFile(path) as z:
        if sorted(z.namelist()) != sorted(set(expected) | {inventory}):
            raise ValueError("Unexpected public ZIP inventory")
        if (sum(i.file_size for i in z.infolist()) > LIMIT
                or any(not i.file_size or i.flag_bits & 1 or i.orig_filename != i.filename
                       or stat.S_IFMT(i.external_attr >> 16) not in (0, stat.S_IFREG)
                       for i in z.infolist())):
            raise ValueError("Invalid, empty or oversized package contents")
        files = {name: z.read(name) for name in expected}
        if z.read(inventory) != pack.manifest({k: pack.digest(v) for k, v in files.items()}):
            raise ValueError("Public ZIP member checksum mismatch")
        return files


def combined(output, version):
    expected = set(BINARIES) | set(STATIC) | {pack.README, *LINUX_TOOLS}
    path = output / pack.VICKIMOD
    if path.stat().st_size > LIMIT:
        raise ValueError("ZIP exceeds launcher size limit")
    with path.open("rb") as stream:
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
    inventory = (output / pack.SUMS).read_bytes()
    if len(inventory) > 16384:
        raise ValueError("Oversized inventory")
    pins = {}
    for line in inventory.decode("ascii").splitlines():
        digest, _, name = line.partition("  ")
        if not re.fullmatch("[a-f0-9]{64}", digest) or name in pins:
            raise ValueError("Invalid checksum entry")
        pins[name] = digest
    if (set(pins) not in ({pack.VICKIMOD}, UNSIGNED - {pack.SUMS}) or pack.manifest(pins) != inventory
            or pins.get(pack.VICKIMOD) != sha):
        raise ValueError("Public ZIP checksum mismatch")
    files = read_zip(path, expected)
    for name, data in files.items():
        if name in LINUX_TOOLS:
            linux_binary(Path(name), data)
        elif name in BINARIES:
            windows_binary(Path(BINARIES[name]), data)
    header = f"VIckiMOD {version} | Windows x64 | Game {GAME}\n".encode()
    if not files[pack.README].startswith(header):
        raise ValueError("ZIP and checkout versions differ")
    manifest = mod_manifest(version, sha, {k: pack.digest(v) for k, v in files.items()})
    data = json_bytes(manifest)
    if MOD_MANIFEST in pins and pack.digest(data) != pins[MOD_MANIFEST]:
        raise ValueError("Launcher recipe checksum mismatch")
    return files, data


def write_mod_manifest(output, version):
    """Reproduce the schema 1 sidecar for an existing combined ZIP."""
    check_unsigned(output)
    _, data = combined(output, version)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        path = Path(temp) / MOD_MANIFEST
        path.write_bytes(data)
        path.replace(output / MOD_MANIFEST)
    print(f"Unsigned manifest: {output / MOD_MANIFEST}")


# Shared files keep the same paths as the launcher's reviewed Core recipe.
# Each plugin adds one ASI and only the tools needed by that plugin.
PARTS = {"core": (*BASE_FILES, "tools/setup_mods.py", "LICENSE.txt", pack.README)}
for plugin in PLUGINS:
    tools = {"coop": ("tools/vickimod_coop_server.exe",),
             "vehicles": (LOGOS_TOOL, LINUX_LOGOS_TOOL),
             "interiors": (CATALOG_TOOL, LINUX_TOOL)}.get(plugin, ())
    PARTS[plugin] = (f"optional/vickimod_{plugin}.asi", *tools)
ARCHIVES = {key: f"vickimod-{key}-win64.zip" for key in PARTS}
UNSIGNED = {pack.VICKIMOD, *ARCHIVES.values(), MOD_MANIFEST, INDEX, pack.SUMS}


def part_files(key, files):
    result = {name: files[name] for name in PARTS[key]}
    if key != "core":
        result[f"licenses/vickimod-{key}.txt"] = files["LICENSE.txt"]
    return result


def index_bytes(output, version, revision, hashes):
    def asset(name):
        return {"file": name, "bytes": (output / name).stat().st_size, "sha256": hashes[name]}

    return json_bytes({
        "schema": 1, "id": "vickimod", "version": version, "gameBuild": GAME,
        "source": revision,
        "packages": [
            {"id": key, "requires": [] if key == "core" else ["core"], **asset(name)}
            for key, name in ARCHIVES.items()
        ],
        "launcher": {"package": asset(pack.VICKIMOD), "manifest": asset(MOD_MANIFEST)},
    })


def release_notes(version, notes):
    guide = f"https://github.com/lugS0/VIckiMOD/blob/v{version}/docs/installation.md"
    return (f"{notes}\n\nDownload **vickimod-core-win64.zip** and the plugin ZIPs you want from this release. "
            f"For the current launcher, use **{pack.VICKIMOD}**, **{MOD_MANIFEST}** and **{MOD_MANIFEST}.sig** together. "
            f"Verify files against **{pack.SUMS}**. See the [installation guide]({guide}). "
            "VIcki, game files, generated catalogs and vehicle packs are separate.\n")


def assemble(output, files, version, revision, notes):
    if sorted(name for members in PARTS.values() for name in members) != sorted(files):
        raise ValueError("Every release file must have exactly one package owner")
    sha = pack.write_archive(output / pack.VICKIMOD, sorted(files.items()), 9, reproducible=True)
    hashes = {pack.VICKIMOD: sha}
    for key, name in ARCHIVES.items():
        hashes[name] = pack.write_archive(output / name, sorted(part_files(key, files).items()), 9,
                                          inventory=f"checksums/{key}.txt", reproducible=True)
    manifest = mod_manifest(version, sha, {k: pack.digest(v) for k, v in files.items()})
    data = json_bytes(manifest)
    (output / MOD_MANIFEST).write_bytes(data)
    hashes[MOD_MANIFEST] = pack.digest(data)
    index = index_bytes(output, version, revision, hashes)
    (output / INDEX).write_bytes(index)
    hashes[INDEX] = pack.digest(index)
    (output / pack.SUMS).write_bytes(pack.manifest(hashes))
    (output / NOTES).write_bytes(release_notes(version, notes).encode())
    proof = verify_assets(output, version, revision)
    print(f"SHA256SUMS.txt digest for local review: {proof}")
    return sha


def verify_assets(output, version, revision):
    """Verify the immutable draft inventory. Never extract or run the binaries."""
    names = {p.name for p in output.iterdir()}
    if names not in (UNSIGNED, UNSIGNED | {NOTES}):
        raise ValueError("Unexpected release asset inventory")
    for path in output.iterdir():
        if path.resolve() != path.absolute() or not path.is_file() or not 0 < path.stat().st_size <= LIMIT:
            raise ValueError(f"Unexpected release file: {path.name}")
    hashes = {name: pack.digest((output / name).read_bytes()) for name in UNSIGNED - {pack.SUMS}}
    if (output / pack.SUMS).read_bytes() != pack.manifest(hashes):
        raise ValueError("Release checksum mismatch")
    files, manifest = combined(output, version)
    if (output / MOD_MANIFEST).read_bytes() != manifest:
        raise ValueError("Launcher recipe mismatch")
    if (output / INDEX).read_bytes() != index_bytes(output, version, revision, hashes):
        raise ValueError("Release index mismatch")
    for name, data in static_files(version, revision).items():
        if files[name] != data:
            raise ValueError(f"Unexpected source data: {name}")
    for key, name in ARCHIVES.items():
        expected = part_files(key, files)
        if read_zip(output / name, expected, f"checksums/{key}.txt") != expected:
            raise ValueError(f"Component differs from verified build: {key}")
    return pack.digest((output / pack.SUMS).read_bytes())


def build(output, version, revision, notes):
    # A new Cargo target directory prevents a stale plugin or tool from being selected.
    check_unsigned(output)
    output.mkdir(parents=True, exist_ok=True)
    if any(p.name not in UNSIGNED | {NOTES} or p.resolve() != p.absolute() or not p.is_file()
           for p in output.iterdir()):
        raise ValueError("Use an isolated release directory")
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        flags = [f"--remap-path-prefix={Path.home()}=/user",
                 f"--remap-path-prefix={ROOT}=/vickimod"]
        env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags),
                   CARGO_PROFILE_RELEASE_DEBUG="0", CARGO_PROFILE_RELEASE_STRIP="debuginfo")
        # Omit wall-clock linker timestamps from the Windows binaries too.
        windows = dict(env, CARGO_ENCODED_RUSTFLAGS="\x1f".join([*flags, "-Clink-arg=/Brepro"]))
        subprocess.run(["cargo", "build", "--locked", "--workspace", "--release",
                        "--target", TARGET, "--target-dir", temp], env=windows, cwd=ROOT, check=True)
        # Rust's bundled linker and the self-contained musl target need no Linux SDK.
        subprocess.run(["cargo", "build", "--locked", "-p", "vickimod-catalog", "-p", "vickimod-vehicles",
                        "--bin", "vickimod-catalog", "--bin", "vickimod-logos", "--release",
                        "--target", LINUX, "--target-dir", temp],
                       env=dict(env, CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="rust-lld"),
                       cwd=ROOT, check=True)
        files = payload(Path(temp) / TARGET / "release", version, revision)
    digest = assemble(output, files, version, revision, notes)
    if sys.platform == "win32":
        # Only the local build has a trusted in-memory payload to compare
        # against. Review of downloaded drafts must never execute their code.
        from check_player_install import check
        packaged = read_zip(output / pack.VICKIMOD, files)
        if packaged != files:
            raise ValueError("Packaged files differ from the local build")
        check(ROOT, packaged)
    return digest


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
        tag_id = verify_tag(args.tag)
    else:
        head = git("rev-parse", "HEAD") + " (local preview)"
    (ROOT / "target").mkdir(exist_ok=True)
    output = ROOT / "dist" / ("public" if tagged else "preview")
    sha = build(output, version, head, notes)
    if tagged:
        if head != check_tag(args.tag, args.event_sha, version) or verify_tag(args.tag) != tag_id:
            raise ValueError("Release source changed during build")
        if "GITHUB_OUTPUT" in os.environ:
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
                print(f"tag_id={tag_id}", file=out)
                print(f"notes={pack.digest((output / NOTES).read_bytes())}", file=out)
                print(f"sums={pack.digest((output / pack.SUMS).read_bytes())}", file=out)
                print(f"commit={head}\nsha256={sha}", file=out)


if __name__ == "__main__":
    main()
