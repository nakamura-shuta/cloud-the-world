#!/bin/bash
# ローカル検証の入口（docs/42 段9）。成功条件はここ1箇所で定義する。
#
# 入口の約束（docs/42 §8.2）:
# - 入力:   引数 `min`（既定・作業中）または `all`（コミット／外部共有の前）
# - 出力:   各段の結果と、最後に一覧。終了コード 0=全部通った / 1=落ちたものが在る
# - 副作用: `target/` にビルド成果物を作る。ソースは書き換えない。
#           ネットワークもAWS資格情報も使わない
# - check:  これ自身が check である
#
# - 落ちても途中で止めない——全部走らせてから一覧で出す（1件ずつだと何周もする）。
# - `--workspace` だけを使う（docs/11 §2.3・2026-08-12実測）。`-p game_app --test X` と行き来すると
#   feature の解決が違い、切替1回あたり271秒かかる（同じスコープなら 7.3秒）。
# - 変異テスト（`mutate.py`）は入れない——ソースを書き換える道具で、検査ではない
#   （docs/42 §8.2）。走らせ方は docs/11 §2.1。
# - ゴールデン15本は合格条件ではない（2026-07-31決定）。差分は中身を見て判断する。

set -uo pipefail
cd "$(dirname "$0")/.." || exit 2

MODE="${1:-min}"
case "$MODE" in
  min|all) ;;
  *) echo "使い方: bash tools/check.sh [min|all]" >&2; exit 2 ;;
esac

FAILED=()
PASSED=()

run() {
  local label="$1"; shift
  printf '\n\033[1m── %s\033[0m\n' "$label"
  if "$@"; then
    PASSED+=("$label")
  else
    FAILED+=("$label ($?)")
  fi
}

# 速い順——落ちるなら早く分かるほうがよい
run "書式（fmt）"            cargo fmt --all -- --check
run "テスト（workspace）"     cargo test --workspace

if [ "$MODE" = all ]; then
  run "lint（clippy）"        cargo clippy --workspace --all-targets -- -D warnings
  # 台帳は段が2つ（判断→TSV→Rust）。片方だけでは見えない（docs/15）
  run "台帳 TSV→Rust"         python3 tools/property_defs.py --check \
                                assets/property-ledger.tsv \
                                crates/iac_core/src/ledger_generated.rs
  run "台帳 判断→TSV"         python3 tools/judgement_check.py
  # `cargo test` からは走らない——ここが唯一の入口
  for t in tools/test_*.py tools/*/test_*.py; do
    # 当たるものが無い並びは、字のまま残る
    [ -e "$t" ] || continue
    run "$(basename "$t")"    python3 "$t"
  done
fi

printf '\n\033[1m══ %s ══\033[0m\n' "$MODE"
for p in "${PASSED[@]}"; do printf '  \033[32m✓\033[0m %s\n' "$p"; done
if [ ${#FAILED[@]} -eq 0 ]; then
  [ "$MODE" = min ] && printf '\n  作業中の確認は通った。**コミット前に `bash tools/check.sh all`**\n'
  exit 0
fi
printf '\n'
for f in "${FAILED[@]}"; do printf '  \033[31m✗\033[0m %s\n' "$f"; done
exit 1
