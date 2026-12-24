"""Measure Baseline for the agent harness eval gate.

Usage: python3 -I scripts/harness_eval.py bundle|tests|crates|coverage
Each prints one JSON line {"metrics": {...}} last; anything before it is build output.
"""
import gzip
import json
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(*argv, cwd=ROOT):
    return subprocess.run(argv, cwd=cwd, check=True, stdout=subprocess.PIPE, text=True).stdout


def bundle():
    """Gzipped bytes of every file in a fresh ui/dist build."""
    dist = ROOT / "ui" / "dist"
    shutil.rmtree(dist, ignore_errors=True)
    subprocess.run(["npm", "run", "build"], cwd=ROOT / "ui", check=True, stdout=sys.stderr)
    size = sum(len(gzip.compress(p.read_bytes(), compresslevel=9, mtime=0))
               for p in dist.rglob("*") if p.is_file())
    return {"ui_bundle_gzip_bytes": size}


def tests():
    """Rust tests nextest finds across the workspace."""
    listing = json.loads(run("cargo", "nextest", "list", "--workspace", "--message-format", "json"))
    return {"rust_tests": listing["test-count"]}


def crates():
    """Crates in the resolved dependency graph, workspace members excluded."""
    meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))
    members = set(meta["workspace_members"])
    return {"dependency_crates": len({n["id"] for n in meta["resolve"]["nodes"]} - members)}


def coverage():
    """Line coverage of baseline-core, in percent."""
    if shutil.which("cargo-llvm-cov") is None:
        sys.exit("cargo-llvm-cov is not installed: cargo install cargo-llvm-cov --locked")
    report = json.loads(run("cargo", "llvm-cov", "nextest", "-p", "baseline-core",
                            "--no-tests=pass", "--json", "--summary-only"))
    return {"core_line_coverage": round(report["data"][0]["totals"]["lines"]["percent"], 2)}


MEASURES = {"bundle": bundle, "tests": tests, "crates": crates, "coverage": coverage}

if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in MEASURES:
        sys.exit(__doc__)
    print(json.dumps({"metrics": MEASURES[sys.argv[1]]()}))
