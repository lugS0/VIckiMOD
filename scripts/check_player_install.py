"""Exercise freshly built player files in isolation. No download or archive CLI."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def save_handoff(repo, root, package):
    # The existing Windows harness looks beside its deps directory. Give
    # it only the packaged binaries, never the developer target's DLLs.
    result = subprocess.run([
        "cargo", "test", "--locked", "-p", "vickimod-core", "--test", "save_events",
        "--no-run", "--message-format=json",
    ], cwd=repo, check=True, stdout=subprocess.PIPE, timeout=900)
    artifacts = (json.loads(line) for line in result.stdout.splitlines())
    [exe] = [a["executable"] for a in artifacts
             if a.get("reason") == "compiler-artifact" and a.get("executable")
             and a["target"]["name"] == "save_events"]
    deps = root / "deps"
    deps.mkdir()
    harness = deps / Path(exe).name
    shutil.copyfile(exe, harness)
    for name in ("mods/vickimod_core.dll", "optional/vickimod_interiors.asi", "optional/vickimod_properties.asi"):
        shutil.copyfile(package / name, root / Path(name).with_suffix(".dll").name)
    test = subprocess.run([harness, "--ignored", "--exact", "native_handoff"],
                          cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
    if test.returncode or b"test native_handoff ... ok" not in test.stdout:
        raise ValueError("Packaged DLL handoff failed\n" + test.stdout.decode(errors="replace"))


def check(repo, files):
    """Called by build_public only after matching the ZIP to fresh compiler outputs."""
    with tempfile.TemporaryDirectory(dir=repo / "target", prefix="VIckiMOD install ") as temp:
        root = Path(temp)
        package = root / "package"
        for name, data in files.items():
            dest = package / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
        for tool, arg, code, usage in (
            ("vickimod-catalog.exe", "--help", 0, b"vickimod-catalog generate"),
            ("vickimod-logos.exe", "--offline", 1, b"usage: vickimod-logos --offline"),
        ):
            run = subprocess.run([package / "tools" / tool, arg], cwd=root,
                                 capture_output=True, timeout=15)
            if run.returncode != code or usage not in run.stdout + run.stderr:
                raise ValueError(f"Unexpected Windows entry point response from {tool}")
        prepared = root / "prepared"
        setup = [sys.executable, "-I", "-B", package / "tools/setup_mods.py", "--out", prepared]
        subprocess.run(setup, cwd=root, check=True, timeout=30)
        retry = subprocess.run(setup, cwd=root, capture_output=True, timeout=30)
        if retry.returncode != 2 or b"Existing installations are never replaced" not in retry.stderr:
            raise ValueError("Setup failed to protect the existing installation")
        installed = {p.relative_to(prepared).as_posix(): p.read_bytes()
                     for p in prepared.rglob("*") if p.is_file()}
        if installed != {n: data for n, data in files.items() if n.startswith("mods/")}:
            raise ValueError("Unexpected clean Core installation")
        save_handoff(repo, root, package)
        print("Verified Windows tools, clean setup, overwrite refusal and packaged DLL handoff")
