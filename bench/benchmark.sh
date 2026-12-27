#!/usr/bin/env bash
set -euo pipefail

BIN="${1:-./target/release/git-impact}"
if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

TMP_REPO=$(mktemp -d /tmp/git-impact-bench-XXXXXX)
trap 'rm -rf "$TMP_REPO"' EXIT

git -C "$TMP_REPO" init -b main -q
git -C "$TMP_REPO" config user.name "Bench"
git -C "$TMP_REPO" config user.email "bench@example.com"
mkdir -p "$TMP_REPO/src" "$TMP_REPO/tests"

python3 - "$TMP_REPO" <<'PY'
import sys, os
root = sys.argv[1]
lines = []
for i in range(40):
    lines.append(f"pub fn service_fn_{i}(x: i32) -> i32 {{\n    let a = x + {i};\n    let b = a * 2;\n    b - {i}\n}}\n")
with open(os.path.join(root, "src/service.rs"), "w") as f:
    f.write("\n".join(lines))
with open(os.path.join(root, "src/handler.rs"), "w") as f:
    f.write("pub fn call() -> i32 { service_fn_5(10) + service_fn_12(20) }\n")
with open(os.path.join(root, "tests/service_test.rs"), "w") as f:
    f.write("#[test]\nfn test_s5() { assert_eq!(service_fn_5(1), 7); }\n")
PY

git -C "$TMP_REPO" add -A
git -C "$TMP_REPO" commit -m "initial" -q

# Modify 2 functions and add comments/refactors across file
python3 - "$TMP_REPO" <<'PY'
import sys, os
p = os.path.join(sys.argv[1], "src/service.rs")
txt = open(p).read()
txt = txt.replace("pub fn service_fn_5(x: i32) -> i32 {", "pub fn service_fn_5(x: i64, scale: i64) -> i64 {")
txt = txt.replace("pub fn service_fn_12(x: i32) -> i32 {", "pub fn service_fn_12(x: i64) -> i64 {")
# Add realistic body edits
txt = txt.replace("let b = a * 2;", "let b = a * 2; // scaled")
open(p, "w").write(txt)
PY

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
  printf "%-38s | %6d ms | %7d bytes | ~%6d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== git-impact Before/After Benchmark ==="
echo "Metric                                 | Latency   | Output Size   | Est. Tokens (~4B/tok)"
echo "---------------------------------------|-----------|---------------|----------------------"
measure "Before: raw git diff"                 git -C "$TMP_REPO" diff
measure "After:  git-impact diff"              "$BIN" --repo "$TMP_REPO" diff
measure "After:  git-impact blast-radius"      "$BIN" --repo "$TMP_REPO" blast-radius --json
