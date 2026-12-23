#!/usr/bin/env python3
"""測定結果を分類台帳（triage.tsv）と突き合わせ、次に扱う1件を決める（docs/69 §5・§10）。

    python3 tools/emu/triage.py                 # 最新の実行を、同じ種類の1つ前と比べる
    python3 tools/emu/triage.py --run <dir> --prev <dir>

出力: <run>/triage.md（人が読む）と <run>/triage.json（ループが読む）。

終了コード（ループの分岐に使う）:
    0  未分類も回帰も無い（＝分類はすべて済んでいる）
    1  未分類がある（台帳に行を足す番）
    3  回帰がある（前回成功していたものが落ちた／修正済の拒否が再び出た）——最優先
    2  入力が無い・読めない

突き合わせの単位は「所見」。所見は次の4種類:
    拒否          エミュレーターが作成を拒んだ（テンプレート拒否・タイムアウトを含む）
    書き出し不可  ゲームが書き出さなかった（秘密の検査など）
    警告あり成功  ゲームは必須の欠落を警告したが、エミュレーターは作った（誤警告の候補）
⛔ 未到達（依存先の失敗で作られなかった）は所見にしない——拒否と数えない（docs/69 §4）。
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REGISTRY = ROOT / "tools" / "emu" / "triage.tsv"
RUNS = ROOT / ".sandbox" / "emu"
CLASSES = {"あ", "い", "う", "え", "入", "未判定"}
FIXED = "修正済"
# loop.sh が渡すセッションID。進展なしの連続回数は同じセッションの中だけで数える
SESSION = os.environ.get("EMU_SESSION", "")

NOISE = [
    (re.compile(r"\s*\(RequestToken:.*$"), ""),
    (re.compile(r"\(Service: [^)]*\)"), ""),
    (re.compile(r"Request ID: [0-9a-f-]+"), ""),
    (re.compile(r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"), "<uuid>"),
    (re.compile(r"\b\d{12}\b"), "<account>"),
    (re.compile(r"emu-\d{8}-\d{6}-\d{3}"), "<stack>"),
]


def die(msg: str):
    """台帳・入力の誤り。終了コード 2（「未分類あり」の 1 と混ぜない）。"""
    print(msg, file=sys.stderr)
    sys.exit(2)


def normalize(reason: str) -> str:
    s = reason or ""
    for pat, rep in NOISE:
        s = pat.sub(rep, s)
    return re.sub(r"\s+", " ", s).strip()[:300]


# 拒否理由が名指しするプロパティ（エミュレーターの言い回し・2026-11-16 の実測から）
NAMED = [
    re.compile(r"requires the (\w+) property"),
    re.compile(r"Value null at '(\w+)'"),
    re.compile(r"for parameter (\w+)"),
    re.compile(r"Unknown Attribute (\w+)"),
    re.compile(r"\b(\w+) is required"),
]
LISTED = [
    re.compile(r"either ([\w, ]+?) (?:or|parameter)"),
    re.compile(r"Parameter\(s\) ([\w ]+?) must be specified"),
]


def named_properties(reason: str) -> list[str]:
    out = [m for pat in NAMED for m in pat.findall(reason)]
    for pat in LISTED:
        for m in pat.findall(reason):
            out += [x for x in re.split(r",\s*|\s+or\s+", m) if x]
    # `either … or MixedInstancesPolicy parameter` の最後の1つ
    out += re.findall(r"or (\w+) parameter", reason)
    return sorted({x for x in out if len(x) >= 3})


def related(reason: str, warned: list[str]) -> str:
    """ゲームの警告が、拒否理由の名指ししたプロパティを指しているか（2026-11-16 Codex 指摘）。

    ⛔ 「同じ資源に警告が在る」だけでは足りない——RDS の拒否は `DBInstanceClass` の欠落だったが、
    警告は `DbSubnetGroupDefaulted`（Subnet Group）で、別の不足だった。
    あり＝対応する警告が在る ／ なし＝名指しのプロパティを指す警告が無い ／ 不明＝理由からプロパティが読めない
    """
    props = named_properties(reason)
    if not props:
        return "不明"
    for p in props:
        pat = re.compile(rf"(?<![A-Za-z]){re.escape(p)}(?![a-z])", re.IGNORECASE)
        if any(pat.search(w) for w in warned):
            return "あり"
    return "なし"


def load_registry(path: Path = REGISTRY) -> list[dict]:
    rows = []
    with path.open(encoding="utf-8") as f:
        lines = [ln for ln in f if ln.strip() and not ln.startswith("#")]
    for r in csv.DictReader(lines, delimiter="\t"):
        r = {k: (v or "").strip() for k, v in r.items()}
        if r["class"] not in CLASSES:
            die(f"⛔ triage.tsv の {r['id']}: class は {sorted(CLASSES)} のどれか（{r['class']!r}）")
        # 裏付けの無い分類を許さない（docs/69 §1 の2）
        if r["class"] != "未判定" and not (r["evidence"] and r["checked"]):
            die(f"⛔ triage.tsv の {r['id']}: {r['class']} には evidence と checked が要る（無ければ 未判定）")
        if r["status"] == FIXED and not r["test"]:
            die(f"⛔ triage.tsv の {r['id']}: 修正済 には回帰テストの名前（test）が要る")
        # い は直しても拒否は残る（案1）——「直った」は「警告が出た」で見るので、期待する警告が要る
        if r["status"] == FIXED and r["class"] == "い" and not r.get("expect_warn"):
            die(f"⛔ triage.tsv の {r['id']}: い の修正済 には expect_warn（出るはずの警告の正規表現）が要る")
        r["_warn"] = re.compile(r["expect_warn"]) if r.get("expect_warn") else None
        r["_case"] = re.compile(r["case_regex"]) if r.get("case_regex") else None
        if r["class"] == "入" and not r["_case"]:
            die(f"⛔ triage.tsv の {r['id']}: 入 は case_regex でその fixture に絞る（盤面由来の拒否を覆わない）")
        r["_re"] = re.compile(r["reason_regex"])
        rows.append(r)
    ids = [r["id"] for r in rows]
    dup = {i for i in ids if ids.count(i) > 1}
    if dup:
        die(f"⛔ triage.tsv の id が重複: {sorted(dup)}")
    return rows


def match(rows: list[dict], kind: str, rtype: str, reason: str, case: str = "") -> dict | None:
    for r in rows:
        # 意図的に壊した fixture の行が、盤面由来の同じ拒否まで覆い隠さないよう、ケースで絞れる
        if r.get("_case") and not r["_case"].search(case):
            continue
        if r["kind"] not in ("*", kind):
            continue
        if r["type"] not in ("*", rtype):
            continue
        if r["_re"].search(reason):
            return r
    return None


def findings(run: dict) -> tuple[list[dict], dict]:
    out, states = [], {}
    for c in run["cases"]:
        warned = defaultdict(list)
        for d in c.get("diagnostics", []):
            warned[d["logical_id"]].append(f"{d['kind']}:{d['detail']}")
        if c.get("stack_status") == "書き出し不可":
            out.append({"case": c["id"], "logical_id": "-", "type": "-", "kind": "書き出し不可",
                        "reason": normalize(c.get("export_error") or ""), "warned": []})
            continue
        for lid, r in c.get("resources", {}).items():
            states[(c["id"], lid)] = r["result"]
            w = warned.get(lid, [])
            if r["result"] == "テンプレート拒否":
                continue  # ケースに1件だけ出す（下）——同居する型ごとに数えない
            if r["result"] in ("拒否", "タイムアウト"):
                reason = normalize(r.get("reason") or c.get("stack_reason") or r["result"])
                out.append({"case": c["id"], "logical_id": lid, "type": r["type"], "kind": "拒否",
                            "reason": reason, "warned": w})
            elif r["result"] == "成功":
                for item in w:
                    if item.startswith("missing_required:"):
                        out.append({"case": c["id"], "logical_id": lid, "type": r["type"],
                                    "kind": "警告あり成功", "reason": item, "warned": w})
        if c.get("stack_status") == "テンプレート拒否":
            named = sorted({r["type"] for r in c.get("resources", {}).values() if r["result"] == "テンプレート拒否"})
            out.append({"case": c["id"], "logical_id": "-", "type": ",".join(named) or "-", "kind": "拒否",
                        "reason": normalize(c.get("stack_reason") or ""), "warned": []})
    return out, states


def pick_runs(run_arg: str | None, prev_arg: str | None) -> tuple[Path, Path | None]:
    if run_arg:
        run = Path(run_arg)
    else:
        all_runs = sorted(p for p in RUNS.glob("*/") if (p / "results.json").exists())
        if not all_runs:
            sys.exit(2)
        run = all_runs[-1]
    if prev_arg:
        return run, Path(prev_arg)
    me = json.loads((run / "results.json").read_text(encoding="utf-8"))
    kind = me["conditions"].get("入力")
    # 比較相手は同じ置き場の中だけから探す——別の置き場（試験の一時ディレクトリ等）と比べない
    earlier = sorted(p for p in run.parent.glob("*/") if (p / "results.json").exists() and p.name < run.name)
    for p in reversed(earlier):
        other = json.loads((p / "results.json").read_text(encoding="utf-8"))
        if other["conditions"].get("入力") == kind:
            return run, p
    return run, None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--run")
    ap.add_argument("--prev")
    ap.add_argument("--registry", default=str(REGISTRY))
    a = ap.parse_args()
    run_dir, prev_dir = pick_runs(a.run, a.prev)
    try:
        run = json.loads((run_dir / "results.json").read_text(encoding="utf-8"))
    except OSError:
        return 2
    rows = load_registry(Path(a.registry))
    found, states = findings(run)
    prev_found, prev_states = (findings(json.loads((prev_dir / "results.json").read_text(encoding="utf-8")))
                               if prev_dir else ([], {}))

    for f in found:
        f["related"] = related(f["reason"], f["warned"]) if f["kind"] == "拒否" else "-"
        row = match(rows, f["kind"], f["type"], f["reason"], f["case"])
        f["row"] = row["id"] if row else None
        f["class"] = row["class"] if row else "未分類"
        f["status"] = row["status"] if row else ""

    # 鍵に理由を入れる——同じ論理IDで `Code` 不足 → `Role` 不足に変わったら「解消1・新規1」に出す
    key = lambda f: (f["case"], f["logical_id"], f["kind"], f["reason"])  # noqa: E731
    now_keys = {key(f) for f in found}
    prev_keys = {key(f) for f in prev_found}
    rows_by_id = {r["id"]: r for r in rows}

    def fixed_but_back(f) -> bool:
        """修正済の行に当たる所見が「直っていない」か（指摘1）。

        あ（書き出しの誤り）は拒否そのものが消えるはず。
        い（診断の漏れ）は拒否が残るのが正常（案1）——期待する警告が出ていなければ回帰。
        う・え・入 は直す対象ではないので回帰にしない。
        """
        if f["status"] != FIXED:
            return False
        row = rows_by_id[f["row"]]
        if row["class"] == "あ":
            return True
        if row["class"] == "い":
            return not any(row["_warn"].search(w) for w in f["warned"])
        return False

    regressions = [f for f in found if prev_states.get((f["case"], f["logical_id"])) == "成功" and f["kind"] == "拒否"]
    regressions += [f for f in found if fixed_but_back(f) and f not in regressions]
    resolved = sorted(prev_keys - now_keys)
    new = [f for f in found if key(f) not in prev_keys] if prev_dir else []

    groups: dict[tuple, list[dict]] = defaultdict(list)
    for f in found:
        groups[(f["class"], f["row"] or "", f["kind"], f["type"], f["reason"])].append(f)

    def priority(g):
        cls, row, kind, rtype, reason = g
        fs = groups[g]
        if any(f in regressions for f in fs):
            return (0, -len(fs))
        if cls == "未分類":
            return (1, -len(fs))
        status = fs[0]["status"]
        if cls in ("あ", "い") and status not in (FIXED, "保留", "記録のみ"):
            return (2, -len(fs))
        # 未判定・保留は「次の1件」にしない——裏付けが取れない限り何周しても同じ1件が選ばれ、
        # 終わらない。利用者へ返す一覧（pending_user）に出す
        return (9, -len(fs))

    order = sorted(groups, key=priority)
    actionable = [g for g in order if priority(g)[0] < 9]
    nxt = actionable[0] if actionable else None

    counts = defaultdict(int)
    for f in found:
        counts[f["class"]] += 1
    used_rows = {f["row"] for f in found if f["row"]}
    stale_rows = [r["id"] for r in rows if r["id"] not in used_rows and r["status"] != FIXED]

    lines = [f"# 分類 {run_dir.name}", "",
             f"- 比較相手: {prev_dir.name if prev_dir else 'なし（初回）'}",
             f"- 所見: {len(found)} 件（" + "・".join(f"{k} {v}" for k, v in sorted(counts.items())) + "）",
             f"- 回帰: {len(regressions)} 件 ／ 新規: {len(new)} 件 ／ 解消: {len(resolved)} 件",
             f"- どの所見にも当たらない台帳の行（修正済を除く）: {', '.join(stale_rows) or 'なし'}", ""]
    if nxt:
        cls, row, kind, rtype, reason = nxt
        ex = groups[nxt][0]
        lines += ["## 次の1件", "", f"- 分類: **{cls}**" + (f"（台帳 `{row}`）" if row else "（台帳に無い——行を足す）"),
                  f"- 種類: {kind} ／ 型: `{rtype}` ／ 件数: {len(groups[nxt])}",
                  f"- 理由: {reason}",
                  f"- 例: `{ex['case']}` の `{ex['logical_id']}`——対応する警告: **{ex['related']}**"
                  f"（同じ資源の警告: {', '.join(ex['warned']) or 'なし'}）", ""]
    else:
        lines += ["## 次の1件", "", "なし——未分類・回帰・未着手の あ/い・未判定 が残っていない。", ""]
    if regressions:
        lines += ["## 回帰", ""] + [f"- `{f['case']}` `{f['logical_id']}` `{f['type']}`: {f['reason']}" for f in regressions] + [""]
    # 「対応あり」は拒否理由のプロパティを指す警告。「同じ資源」は別の不足の警告も数える——分類の根拠にしない
    lines += ["## 所見（グループ）", "", "| 優先 | 分類 | 台帳 | 種類 | 型 | 件数 | 対応あり | 対応不明 | 同じ資源に警告 | 理由 |",
              "|---:|---|---|---|---|---:|---:|---:|---:|---|"]
    for g in order:
        cls, row, kind, rtype, reason = g
        fs = groups[g]
        lines.append(f"| {priority(g)[0]} | {cls} | {row} | {kind} | `{rtype}` | {len(fs)} | "
                     f"{sum(1 for f in fs if f['related'] == 'あり')} | {sum(1 for f in fs if f['related'] == '不明')} | "
                     f"{sum(1 for f in fs if f['warned'])} | {reason.replace('|', '/')} |")
    if resolved:
        lines += ["", "## 解消（前回あって今回無い）", ""] + [f"- `{c}` `{l}` {k}: {r}" for c, l, k, r in resolved]
    # 利用者が決めて「記録のみ」にした未判定は返さない——返すのは判断待ち（未着手の未判定・保留）だけ
    pending = [g for g in order
               if groups[g][0]["status"] == "保留" or (g[0] == "未判定" and groups[g][0]["status"] != "記録のみ")]
    if pending:
        lines += ["", "## 利用者へ返すもの（未判定・保留——ループでは扱わない）", ""]
        lines += [f"- {g[0]} `{g[1]}` `{g[3]}` ×{len(groups[g])}: {g[4]}" for g in pending]
    # 進展なしの検出: 前回と同じ「次の1件」が続いた回数
    streak = 0
    if prev_dir and nxt and (prev_dir / "triage.json").exists():
        pj = json.loads((prev_dir / "triage.json").read_text(encoding="utf-8"))
        pn = pj.get("next") or {}
        same_session = SESSION and pj.get("session") == SESSION
        if same_session and [pn.get(k) for k in ("class", "row", "kind", "type", "reason")] == list(nxt):
            streak = pj.get("same_next_streak", 0) + 1
    case_files = {c["id"]: c.get("file") for c in run["cases"]}
    (run_dir / "triage.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    (run_dir / "triage.json").write_text(json.dumps({
        "run": run_dir.name, "prev": prev_dir.name if prev_dir else None,
        "next": {"class": nxt[0], "row": nxt[1], "kind": nxt[2], "type": nxt[3], "reason": nxt[4],
                 "examples": [{**{k: f[k] for k in ("case", "logical_id", "warned", "related")},
                               "template": case_files.get(f["case"]),
                               "events": str(run_dir / "cases" / re.sub(r"[^A-Za-z0-9._-]", "_", f["case"]) / "events.json")}
                              for f in groups[nxt][:3]]} if nxt else None,
        "same_next_streak": streak,
        "session": SESSION,
        "pending_user": len(pending),
        "regressions": len(regressions), "unclassified": counts.get("未分類", 0), "counts": counts,
    }, ensure_ascii=False, indent=1), encoding="utf-8")
    print(run_dir / "triage.md")
    if regressions:
        return 3
    return 1 if counts.get("未分類") else 0


if __name__ == "__main__":
    sys.exit(main())
