"""Replay one fixed, two-hop symbol query per historical JS issue."""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

CASES = json.loads(Path(__file__).with_name("cases.json").read_text())


def snapshot(case, root):
    """Fetch only a public base commit. No dependency installation or builds."""
    path = root / case["issue"]
    url = "https://github.com/" + case["project"] + ".git"
    subprocess.run(["git", "init", "-q", path], check=True)
    subprocess.run(
        ["git", "fetch", "-q", "--no-tags", "--depth=1", url, case["base"]],
        cwd=path, check=True,
    )
    subprocess.run(["git", "checkout", "-q", "--detach", case["base"]], cwd=path, check=True)
    return path


def score(case, result):
    targets = set(case["targets"])
    candidates = set(result["candidate_tests"])
    hints = {item["file"] for item in result.get("suggested_tests", [])}
    return {
        "issue": case["issue"],
        "symbol": case["symbol"],
        "targets": len(targets),
        "matched": len(targets & candidates) if targets else None,
        "suggested": len(targets & hints) if targets else None,
        "candidates": len(candidates),
        "files": len(result["impacted_files"]),
    }


def run(case, path, binary):
    for name in [case["symbol"].split("#")[0], *case["targets"]]:
        if not (path / name).is_file():
            raise FileNotFoundError(path / name)
    out = subprocess.check_output(
        [binary, "blast-radius", "--symbol", case["symbol"], "--max-depth", "2",
         "--resolved-only", "--json"],
        cwd=path, env=dict(os.environ, GIT_IMPACT_NO_CACHE="1"),
    )
    return score(case, json.loads(out))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--fetch", action="store_true", help="Download temporary base checkouts")
    source.add_argument("--snapshots", type=Path, help="Use existing checkouts named by issue number")
    parser.add_argument("--binary", default="git-impact")
    parser.add_argument("--issue", choices=[c["issue"] for c in CASES], action="append")
    parser.add_argument("--axios-helper", action="store_true",
                        help="Run the separate Axios utility query from the agent study")
    args = parser.parse_args()
    if args.axios_helper and args.issue:
        parser.error("Run the follow-up query separately from the initial cases")
    binary = shutil.which(args.binary)
    if not binary:
        parser.error(f"Executable not found: {args.binary}")
    writer = None
    for case in CASES:
        if args.axios_helper:
            if case["issue"] != "11145":
                continue
            case = dict(case, symbol="lib/utils.js#toJSONObject")
        if args.issue and case["issue"] not in args.issue:
            continue
        with tempfile.TemporaryDirectory() as tmp:
            path = snapshot(case, Path(tmp)) if args.fetch else args.snapshots / case["issue"]
            row = run(case, path, Path(binary).resolve())
            if writer is None:
                writer = csv.DictWriter(sys.stdout, fieldnames=list(row))
                writer.writeheader()
            writer.writerow(row)


if __name__ == "__main__":
    main()
