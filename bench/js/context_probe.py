"""Measure stdout on identical queries separately from complete agent turns."""
import argparse
import csv
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from probe import CASES, snapshot


# A separate stress sample. Never include these in the six-issue denominator.
SHARED = {
    "11145": "lib/utils.js#isPlainObject",
    "21677": "lib/rules/utils/ast-utils.js#isTokenOnSameLine",
    "24593": "lib/Compilation.js#Compilation",
}


def measure(case, raw, tokenizer=None):
    targets = set(case["targets"])
    row = {"issue": case["issue"], "symbol": case["symbol"], "targets": len(targets)}
    for mode, content in raw.items():
        text = content.decode("utf-8")
        paths = {
            line.strip().split()[1]
            for line in text.splitlines() if line.strip().startswith("[TEST] ")
        }
        row[mode + "_bytes"] = len(content)
        if tokenizer:
            row[mode + "_tokens"] = len(tokenizer.encode_ordinary(text))
        row[mode + "_matched"] = len(targets & paths) if targets else None
    return row


def compare(case, cwd, binary, baseline=None):
    args = ["blast-radius", "--symbol", case["symbol"], "--max-depth", "2", "--resolved-only"]
    env = dict(os.environ, GIT_IMPACT_NO_CACHE="1", GIT_IMPACT_COMPACT="0")

    def execute(tool, *flags):
        return subprocess.check_output([tool, *args, *flags], cwd=cwd, env=env)

    full = execute(binary, "--full")
    if baseline and full != execute(baseline):
        raise ValueError(f"Full output changed for {case['symbol']}")
    return {"full": full, "compact": execute(binary, "--compact"),
            "tests": execute(binary, "--tests-only")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--fetch", action="store_true")
    source.add_argument("--snapshots", type=Path)
    parser.add_argument("--binary", default="git-impact")
    parser.add_argument("--baseline", help="Also verify the original text byte for byte")
    parser.add_argument("--shared", action="store_true", help="Run separate shared-utility cases")
    parser.add_argument("--tokens", action="store_true", help="Use tiktoken with o200k_base")
    parser.add_argument("--save", type=Path, help="Save stdout from each invocation")
    args = parser.parse_args()

    def resolve(name):
        path = shutil.which(name)
        if not path:
            parser.error(f"Executable not found: {name}")
        return Path(path).resolve()

    binary = resolve(args.binary)
    baseline = resolve(args.baseline) if args.baseline else None
    tokenizer = None
    if args.tokens:
        import tiktoken
        tokenizer = tiktoken.get_encoding("o200k_base")
    if args.save:
        args.save.mkdir(exist_ok=True, parents=True)
    writer = None
    for case in CASES:
        issue = case["issue"]
        if args.shared:
            if issue not in SHARED:
                continue
            case = dict(case, symbol=SHARED[issue], targets=[])
        with tempfile.TemporaryDirectory() as tmp:
            cwd = snapshot(case, Path(tmp)) if args.fetch else args.snapshots / issue
            raw = compare(case, cwd, binary, baseline)
            row = measure(case, raw, tokenizer)
            if args.save:
                for mode, content in raw.items():
                    (args.save / f"{issue}-{mode}.txt").write_bytes(content)
            if writer is None:
                writer = csv.DictWriter(sys.stdout, fieldnames=list(row))
                writer.writeheader()
            writer.writerow(row)
            sys.stdout.flush()


if __name__ == "__main__":
    main()
