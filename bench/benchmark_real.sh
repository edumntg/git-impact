#!/usr/bin/env bash
set -euo pipefail

# Real-world open-source benchmark against real commit range of BurntSushi/ripgrep
BIN="${1:-./target/release/git-impact}"
REPO_URL="https://github.com/BurntSushi/ripgrep.git"
WORKDIR="/tmp/bench-real-ripgrep-history"

if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

if [ ! -d "$WORKDIR/.git" ]; then
  git clone --depth 30 --quiet "$REPO_URL" "$WORKDIR"
fi

BASE_REV="HEAD~15"
HIST_FILE="crates/searcher/src/searcher/mod.rs"
HIST_SYM="Searcher::search_slice"

measure() {
  local label="$1"
  shift
  local start end elapsed_ms bytes tokens
  start=$(date +%s%3N)
  local out
  out=$("$@" 2>&1 || true)
  end=$(date +%s%3N)
  elapsed_ms=$((end - start))
  bytes=${#out}
  tokens=$(( (bytes + 3) / 4 ))
  printf "%-42s | %6d ms | %8d bytes | ~%7d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== git-impact Real-World Open-Source Benchmark (BurntSushi/ripgrep) ==="
echo "Source: $REPO_URL ($BASE_REV..$(git -C "$WORKDIR" rev-parse --short HEAD))"
echo "Metric                                     | Latency   | Output Size    | Est. Tokens (~4B/tok)"
echo "-------------------------------------------|-----------|----------------|----------------------"
measure "Before: git diff $BASE_REV (raw)"          git -C "$WORKDIR" diff "$BASE_REV"
measure "After:  git-impact diff --base $BASE_REV"  "$BIN" --repo "$WORKDIR" diff --base "$BASE_REV"
measure "After:  git-impact blast-radius --json"    "$BIN" --repo "$WORKDIR" blast-radius --base "$BASE_REV" --json
measure "Before: git log -n 5 -p searcher/mod.rs"   git -C "$WORKDIR" log -n 5 -p -- "$HIST_FILE"
measure "After:  git-impact history --symbol"       "$BIN" --repo "$WORKDIR" history "$HIST_FILE" --symbol "$HIST_SYM" --limit 5 --json
