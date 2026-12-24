"""Verify a VIckiMOD draft locally. Only the explicit publish command can change GitHub."""

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_public as build
from build_public import INDEX, MOD_MANIFEST, NOTES, PUBLISHER, UNSIGNED, pack

REPO = "lugS0/VIckiMOD"
NAMESPACES = {MOD_MANIFEST: "vicki-mod-v1", INDEX: "vickimod-index-v1"}
SIGNATURES = {name + ".sig" for name in NAMESPACES}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_signature(path, namespace, publisher):
    with tempfile.TemporaryDirectory() as temp:
        allowed = Path(temp) / "allowed_signers"
        allowed.write_bytes(f'lugS0 namespaces="{namespace}" {publisher}\n'.encode())
        data = path.read_bytes()
        subprocess.run(["ssh-keygen", "-Y", "verify", "-f", allowed, "-I", "lugS0", "-n",
                        namespace, "-s", str(path) + ".sig"], input=data, check=True)
        return data


def verify_downloads(folder, version, plugins, publisher=PUBLISHER):
    """Check selected components against a signed release index without extracting them."""
    path = folder / INDEX
    require(path.stat().st_size <= 256 * 1024, "Index exceeds size limit")
    index = json.loads(check_signature(path, NAMESPACES[INDEX], publisher))
    require(index["schema"] == 1 and index["id"] == "vickimod" and index["version"] == version
            and index["gameBuild"] == build.GAME, "Wrong release or game build")
    packages = {item["id"]: item for item in index["packages"]}
    require(len(packages) == len(index["packages"]), "Duplicate package")
    for key in dict.fromkeys(["core", *plugins]):
        item = packages[key]
        name = build.ARCHIVES[key]
        require(item["file"] == name and item["requires"] == ([] if key == "core" else ["core"]),
                f"Unexpected package definition for {key}")
        file = folder / name
        require(file.is_file() and file.stat().st_size == item["bytes"] <= build.LIMIT
                and pack.digest(file.read_bytes()) == item["sha256"], f"Wrong package: {name}")
        print(f"Verified {name} for VIckiMOD {version}")


def sign(path, namespace, key, publisher):
    # Pass only the pinned public key to the agent in the real release path.
    subprocess.run(["ssh-keygen", "-Y", "sign", "-f", key, "-n", namespace, path],
                   stdin=subprocess.DEVNULL, check=True)
    check_signature(path, namespace, publisher)


def gh(*args):
    return subprocess.check_output(["gh", *args])


def api(endpoint, *args):
    return gh("api", "--hostname", "github.com", f"repos/{REPO}/{endpoint}", *args)


class GitHubDraft:
    def __init__(self, tag, tag_id, notes):
        self.tag = tag
        self.notes = notes
        self.tag_id = tag_id
        self.repo = "github.com/" + REPO
        info = json.loads(gh("release", "view", tag, "--repo", self.repo, "--json", "databaseId"))
        self.release = f"releases/{int(info['databaseId'])}"

    def inspect(self):
        ref = json.loads(api("git/ref/tags/" + self.tag))
        require(ref["object"]["sha"] == self.tag_id and ref["object"]["type"] == "tag",
                "Remote tag changed")
        info = json.loads(api(self.release))
        require(info["draft"] and info["tag_name"] == self.tag and info["name"] == "VIckiMOD " + self.tag
                and info["prerelease"] == ("-" in self.tag), "Unexpected draft or release channel")
        require((info["body"] or "").replace("\r\n", "\n").strip() == self.notes.strip(),
                "Draft notes differ from the tagged changelog")
        assets = {asset["name"]: asset for asset in info["assets"]}
        require(len(assets) == len(info["assets"]) and all(
            a["state"] == "uploaded" and 0 < a["size"] <= build.LIMIT for a in assets.values()),
            "Invalid or incomplete draft assets")
        # Download counters change during review. Compare immutable asset IDs,
        # byte counts and digests instead of mutable response metadata.
        return {name: {key: item.get(key) for key in ("id", "size", "digest")}
                for name, item in assets.items()}

    def download(self, asset, path):
        blob = api(f"releases/assets/{int(asset['id'])}", "-H", "Accept: application/octet-stream")
        require(len(blob) == asset["size"], "Incomplete asset download")
        path.write_bytes(blob)

    def upload(self, paths):
        # Never replace an existing signature. A retry verifies any previous upload.
        gh("release", "upload", self.tag, "--repo", self.repo, *paths)

    def finish(self):
        args = ["--method", "PATCH", "-F", "draft=false"]
        if "-" in self.tag:
            args.extend(["-f", "make_latest=false"])
        result = json.loads(api(self.release, *args))
        require(not result["draft"] and result["tag_name"] == self.tag, "Could not confirm publication")
        print(result["html_url"])


class LocalDraft:
    """A disposable release directory. This path has no GitHub operations."""

    def __init__(self, source, folder):
        self.folder = folder
        folder.mkdir()
        for name in UNSIGNED:
            shutil.copyfile(source / name, folder / name)
        self.finished = False

    def inspect(self):
        require(not self.finished, "Draft already finalized")
        return {p.name: pack.digest(p.read_bytes()) for p in self.folder.iterdir()}

    def download(self, asset, path):
        shutil.copyfile(self.folder / path.name, path)

    def upload(self, paths):
        for path in paths:
            target = self.folder / path.name
            require(not target.exists(), "Signature already exists")
            shutil.copyfile(path, target)

    def finish(self):
        self.finished = True


def review(draft, folder, version, revision, expected, publisher):
    assets = draft.inspect()
    require(UNSIGNED <= set(assets) <= UNSIGNED | SIGNATURES, "Unexpected draft asset inventory")
    folder.mkdir()
    draft.download(assets[pack.SUMS], folder / pack.SUMS)
    require(pack.digest((folder / pack.SUMS).read_bytes()) == expected, "Wrong build checksum pin")
    for name in sorted(UNSIGNED - {pack.SUMS}):
        draft.download(assets[name], folder / name)
    require(build.verify_assets(folder, version, revision) == expected, "Inventory changed during verification")
    for name, namespace in NAMESPACES.items():
        signature = name + ".sig"
        if signature in assets:
            draft.download(assets[signature], folder / signature)
            check_signature(folder / name, namespace, publisher)
    print(f"Verified VIckiMOD {version}, source {revision}, checksum file {expected}")
    return assets


def finalize(draft, version, revision, expected, *, publisher=PUBLISHER, key=None, write=False):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve(strict=True)
        first = root / "review"
        before = review(draft, first, version, revision, expected, publisher)
        if not write:
            print("Review only. No signatures or uploads requested.")
            return
        if key is None:
            key = root / "lugS0.pub"
            key.write_bytes((publisher + "\n").encode())
        pending = []
        for name, namespace in NAMESPACES.items():
            if name + ".sig" not in before:
                sign(first / name, namespace, key, publisher)
                pending.append(first / (name + ".sig"))
        require(draft.inspect() == before, "Draft changed during review")
        if pending:
            draft.upload(pending)
        # Use a fresh directory and the remote bytes, including both signatures.
        after = review(draft, root / "confirm", version, revision, expected, publisher)
        require(set(after) == UNSIGNED | SIGNATURES, "Missing signatures")
        require(all(after[k] == before[k] for k in before) and draft.inspect() == after,
                "Draft changed before publication")
        draft.finish()


def rehearse(source):
    version, notes = build.release_info()
    revision = build.git("rev-parse", "HEAD") + " (local preview)"
    expected = build.verify_assets(source, version, revision)
    require((source / NOTES).read_bytes() == build.release_notes(version, notes).encode(),
            "Release notes mismatch")
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve(strict=True)
        key = root / "test-key"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
        public = " ".join(key.with_suffix(".pub").read_text().split()[:2])
        draft = LocalDraft(source, root / "draft")
        finalize(draft, version, revision, expected, publisher=public, key=key, write=True)
        require(draft.finished, "Incomplete rehearsal")
        verify_downloads(draft.folder, version, build.PLUGINS, public)
        print("Rehearsal passed. No remote changes.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("rehearse").add_argument("directory", type=Path)
    verify = commands.add_parser("verify")
    verify.add_argument("directory", type=Path)
    verify.add_argument("version", help="expected VIckiMOD version without v")
    verify.add_argument("plugins", nargs="*", help="plugin ids, e.g. gps vehicles (Core is always checked)")
    for action in ("review", "publish"):
        command = commands.add_parser(action)
        command.add_argument("tag")
        command.add_argument("--sums-sha256", required=True, help="trusted SHA-256 from the Windows build log")
    args = parser.parse_args()
    if args.action == "verify":
        if not set(args.plugins) <= set(build.PLUGINS):
            parser.error("Expected plugin IDs from " + ", ".join(build.PLUGINS))
        verify_downloads(args.directory.resolve(), args.version, args.plugins)
        return
    if args.action == "rehearse":
        rehearse(args.directory.resolve())
        return
    version, notes = build.release_info()
    require(re.fullmatch("[0-9a-f]{64}", args.sums_sha256), "Invalid checksum pin")
    head = build.check_tag(args.tag, build.git("rev-parse", "HEAD"), version)
    tag_id = build.verify_tag(args.tag)
    require(json.loads(gh("api", "--hostname", "github.com", "user"))["login"] == "lugS0",
            "Select the lugS0 GitHub CLI profile")
    draft = GitHubDraft(args.tag, tag_id, build.release_notes(version, notes))
    finalize(draft, version, head, args.sums_sha256, write=args.action == "publish")


if __name__ == "__main__":
    main()
