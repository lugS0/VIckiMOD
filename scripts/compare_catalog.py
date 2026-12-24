"""Time two local catalog generators sequentially and require exact JSON parity."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "target/release" / ("vickimod-catalog.exe" if sys.platform == "win32" else "vickimod-catalog")


def compare(left, right, path="$"):
    """Keep list order, require the same fields and compare floats without tolerance."""
    if isinstance(left, dict) and isinstance(right, dict):
        if left.keys() != right.keys():
            raise ValueError(f"Different fields at {path}")
        for key, item in left.items():
            compare(item, right[key], f"{path}.{key}")
    elif isinstance(left, list) and isinstance(right, list):
        if len(left) != len(right):
            raise ValueError(f"Different lengths at {path} ({len(left)} and {len(right)})")
        for i, (a, b) in enumerate(zip(left, right, strict=True)):
            compare(a, b, f"{path}[{i}]")
    elif left != right or isinstance(left, bool) != isinstance(right, bool):
        raise ValueError(f"Different values at {path}")


def verify(reference, candidate):
    counts = []
    for suffix in (".json", ".review.json"):
        expected = json.loads(reference.with_suffix(suffix).read_bytes())
        actual = json.loads(candidate.with_suffix(suffix).read_bytes())
        compare(expected, actual)
        counts.append(len(actual["interiors"]) if suffix == ".json" else len(actual))
    if not counts[0]:
        raise ValueError("Empty catalog")
    print(f"Exact JSON parity for {counts[0]} placements and {counts[1]} review entries")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--game-dir", type=Path, required=True)
    parser.add_argument("--mandy-tools-dir", type=Path, required=True,
                        help="trusted local Python reference modules")
    parser.add_argument("--rust", type=Path, default=RUST, help="built release executable")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--rust-first", action="store_true", help="reverse run order for warm-cache checks")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 64:
        parser.error("Use 1 to 64 workers")
    runs = [
        ("python", [sys.executable, "-I", "-B", "-X", "utf8", ROOT / "tools/build_interior_catalog.py",
                    "--mandy-tools-dir", args.mandy_tools_dir.resolve()]),
        ("rust", [args.rust.resolve(strict=True), "generate"]),
    ]
    elapsed = {}
    with tempfile.TemporaryDirectory(prefix="vickimod-catalog-") as folder:
        base = Path(folder)
        for name, command in reversed(runs) if args.rust_first else runs:
            command.extend(["--game-dir", args.game_dir.resolve(), "--jobs", str(args.jobs),
                            "--out", base / f"{name}.json"])
            start = time.perf_counter()
            subprocess.run(command, check=True)
            elapsed[name] = time.perf_counter() - start
            print(f"{name} ({args.jobs} workers) {elapsed[name]:.3f} s", flush=True)
        verify(base / "python.json", base / "rust.json")
    print(f"Python / Rust time ratio {elapsed['python'] / elapsed['rust']:.2f}x")


if __name__ == "__main__":
    main()
