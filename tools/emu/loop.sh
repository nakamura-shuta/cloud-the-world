#!/usr/bin/env bash
# 測定の1周 = 前提の確認 → 起動 → 書き出し → デプロイ → 分類（docs/69 §10）。
#
#   bash tools/emu/loop.sh                      # 書き出しからやり直す（cargo が走る）
#   bash tools/emu/loop.sh --reuse <書き出し先>  # 書き出し済みを流し直す（台帳だけ直したとき）
#   bash tools/emu/loop.sh --new-session        # 周回の数え直し（新しいループを始めるとき）
#
# 直す作業はこのスクリプトの外（Skill emu-export-loop）。ここは測って分けるだけ。
#
# 終了コード:
#   0 未分類も回帰も無い  1 未分類がある  3 回帰がある（triage.py と同じ）
#   4 前提を満たさない（他の cargo・空きメモリ）  5 書き出しが失敗  6 デプロイが失敗
#   7 進展なし（同じ「次の1件」が3周続いた）  8 周回の上限（EMU_MAX_ITER・既定 6）
# 7・8 は「止まって利用者へ返す」合図——続けて回さない。
set -euo pipefail
cd "$(dirname "$0")/../.."

TS="$(date +%Y%m%d-%H%M%S)"
LOGS=".sandbox/emu-logs"
mkdir -p "$LOGS"

# --- 0. 前提（Skill rust-build-test §0）---
# エディタの rust-analyzer も保存のたびに `cargo check` を走らせるので、即座に失敗させず
# 黙って待つ（失敗→再試行の往復でトークンを使わない）
waited=0
while pgrep -f "cargo (test|build|check|clippy|run)" >/dev/null; do
  if (( waited >= ${EMU_WAIT_CARGO:-600} )); then
    echo "⛔ 他の cargo が ${waited}秒 終わらない——2本同時に回さない" >&2
    exit 4
  fi
  (( waited == 0 )) && echo "他の cargo の終了を待つ（最大 ${EMU_WAIT_CARGO:-600}秒）"
  sleep 10
  waited=$((waited + 10))
done
free="$(memory_pressure 2>/dev/null | awk -F': ' '/free percentage/{gsub("%","",$2); print $2}')"
if [[ -n "$free" && "$free" -lt "${EMU_MIN_FREE:-20}" && -z "${EMU_FORCE:-}" ]]; then
  echo "⛔ 空きメモリ ${free}%（下限 ${EMU_MIN_FREE:-20}%）——アプリを閉じてから。強行は EMU_FORCE=1" >&2
  exit 4
fi
echo "空きメモリ ${free:-?}%"

# --- 周回の上限（終わらないループを作らない）---
# 1行目 = セッションID、2行目 = 周回数。セッションIDは triage.py へ渡し、
# 進展なしの連続回数を新しいセッションへ持ち越さない
SESSION=".sandbox/emu/session"
mkdir -p .sandbox/emu
if [[ "${1:-}" == "--new-session" || ! -f "$SESSION" ]]; then
  printf '%s\n0\n' "$TS" >"$SESSION"
  [[ "${1:-}" == "--new-session" ]] && shift
fi
sid="$(sed -n 1p "$SESSION")"
n="$(sed -n 2p "$SESSION")"
if (( n >= ${EMU_MAX_ITER:-6} )); then
  echo "⛔ 周回の上限 ${EMU_MAX_ITER:-6} に達した——利用者へ返す（続けるなら --new-session）" >&2
  exit 8
fi
printf '%s\n%s\n' "$sid" $((n + 1)) >"$SESSION"
export EMU_SESSION="$sid"
echo "周回 $((n + 1)) / ${EMU_MAX_ITER:-6}（セッション ${sid}）"

# 周ごとにまっさらなエミュレーターで測る——スタックを消してもバケットが残り、次の周で
# 「already exists」と拒否された（2026-11-16）。状態はメモリ上だけなので、起動し直せば消える
if [[ "${EMU_FRESH:-1}" == 1 ]]; then bash tools/emu/stop.sh >/dev/null; fi
bash tools/emu/start.sh || { echo "⛔ エミュレーターを起動できない" >&2; exit 6; }

# --- 1. 書き出し（本番の export_cfn_template を通す・crates/game_app/tests/emu_export.rs）---
if [[ "${1:-}" == "--reuse" ]]; then
  EXP="${2:?--reuse には書き出し先を渡す}"
else
  EXP=".sandbox/emu-export/$TS"
  log="$LOGS/$TS-export.log"
  echo "書き出し中（cargo）… $log"
  if ! EMU_EXPORT_DIR="$PWD/$EXP" cargo test --workspace --test iac_document emu_export:: >"$log" 2>&1; then
    echo "⛔ 書き出しテストが落ちた: $log" >&2
    grep -E "^error|panicked|FAILED" "$log" | head -10 >&2 || true
    exit 5
  fi
  # 0 件で成功に見えるのを防ぐ（Skill rust-build-test §3）
  if ! grep -q "test result: ok. 1 passed" "$log"; then
    echo "⛔ 書き出しテストが1件も走っていない: $log" >&2
    exit 5
  fi
fi
[[ -f "$EXP/manifest.json" ]] || { echo "⛔ $EXP/manifest.json が無い" >&2; exit 5; }

# --- 2. デプロイ ---
log="$LOGS/$TS-deploy.log"
if ! python3 tools/emu/deploy.py "$EXP" >"$log" 2>&1; then
  echo "⛔ デプロイが失敗: $log" >&2
  tail -5 "$log" >&2
  exit 6
fi
tail -1 "$log"

# --- 3. 分類 ---
set +e
python3 tools/emu/triage.py --run "$(dirname "$(sed -n 's/^結果: //p' "$log" | tail -1)")" >/dev/null
rc=$?
set -e
# 台帳の誤り（2）では triage.json が作られない——読みに行かずにそのまま返す
if [[ "$rc" == 2 ]]; then
  echo "⛔ 分類台帳の誤り——tools/emu/triage.tsv を直してから --reuse で流し直す" >&2
  exit 2
fi
# 実行のパスは deploy の出力から取る——`ls | tail -1` は別の置き場（docs/ など）を拾う
run="$(dirname "$(sed -n 's/^結果: //p' "$log" | tail -1)")"
[[ -f "$run/triage.json" ]] || { echo "⛔ $run/triage.json が無い" >&2; exit 2; }
# 出力は短く（トークン節約）——詳細は triage.md、機械が読むのは triage.json
python3 - "$run/triage.json" <<'PY_SUMMARY_END'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
c = d["counts"]
print(f"所見 {sum(c.values())}（" + "・".join(f"{k}{v}" for k, v in sorted(c.items())) + f"） 回帰 {d['regressions']} 利用者へ {d['pending_user']} 連続 {d['same_next_streak']}")
n = d["next"]
if n:
    e = n["examples"][0]
    print(f"次: [{n['class']}{'/' + n['row'] if n['row'] else ''}] {n['kind']} {n['type']} — {n['reason'][:160]}")
    print(f"  例: {e['case']} {e['logical_id']} 対応する警告={e.get('related', '-')}（同じ資源: {','.join(w.split(':')[1] if w.startswith('diagnostic:') else w for w in e['warned']) or 'なし'}）")
    print(f"  {e['template']}")
    print(f"  {e['events']}")
else:
    print("次: なし")
print(sys.argv[1].replace("triage.json", "triage.md"))
PY_SUMMARY_END
streak="$(python3 -c "import json,sys;print(json.load(open(sys.argv[1]))['same_next_streak'])" "$run/triage.json")"
if [[ "$rc" != 3 ]] && (( streak >= 2 )); then
  echo "⛔ 同じ「次の1件」が3周続いた——進展なし。利用者へ返す" >&2
  exit 7
fi
exit "$rc"
