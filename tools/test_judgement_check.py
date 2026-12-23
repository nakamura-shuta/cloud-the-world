#!/usr/bin/env python3
"""`judgement_check.py` の照合規則の検査（`test_property_defs.py` と同じ立ち位置）。

**拒否の枝は台帳のデータでは通らない**——いま台帳は判断ソースと一致しているので、
番人を**緩めても**（note を部分一致にする・「ちょうど1行」を「1行以上」にする）
本物の台帳では緑のまま通る。**緩めた番人は番人ではない**ので、
ここで壊れた入力を直接与えて「ちゃんと落とすこと」を確かめる。

実行:
    python3 tools/test_judgement_check.py
"""

from __future__ import annotations

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))

from judgement_check import check, count_problem  # noqa: E402

# 判断のタプルは `(state, sim_effect, cdk_prop, cli_flag, note)`
J = ("✅", "✅", "timeout", "--timeout", "実行時間の上限")
TABLE = {"svc": {"Function.Timeout": J}}


def row(**over: str) -> dict:
    """台帳の1行。既定は**判断と一致する**行で、検査ごとに1箇所だけ崩す。"""
    base = {
        "service": "svc",
        "cfn_resource": "AWS::Lambda::Function",
        "cfn_property": "Timeout",
        "type": "integer",
        "flags": "",
        "sensitivity": "normal",
        "state": "✅",
        "sim_effect": "✅",
        "cdk_prop": "timeout",
        "cli_flag": "--timeout",
        "note": "実行時間の上限",
    }
    base.update(over)
    return base


# (名前, 行, 期待: True=通る / False=落とす)
CASES: list[tuple[str, list[dict], bool]] = [
    ("完全に一致", [row()], True),
    # --- note の2通りの一致 ---
    ("noteが判断そのもの", [row(note="実行時間の上限")], True),
    ("noteがスキーマ由来 / 判断", [row(note="スキーマの説明 / 実行時間の上限")], True),
    ("noteが ` / ` 無しで連結", [row(note="スキーマの説明実行時間の上限")], False),
    # 部分一致・前方一致で緩めない——緩めるとこの3件が通り、
    # 「判断側に書き足したのに台帳が古い」ずれがそのまま生き残る
    ("noteの途中に判断がある", [row(note="前 / 実行時間の上限 / 後ろ")], False),
    ("noteが判断で始まる（前方一致）", [row(note="実行時間の上限。さらに追記")], False),
    ("noteが判断より短い（判断側で書き足した）", [row(note="実行時間の")], False),
    ("noteが空", [row(note="")], False),
    # --- 残り4列は完全一致 ---
    ("stateが違う", [row(state="📦")], False),
    ("sim_effectが違う", [row(sim_effect="🔨")], False),
    ("cdk_propが違う", [row(cdk_prop="timeoutSeconds")], False),
    ("cli_flagが違う", [row(cli_flag="--timeout-sec")], False),
    # --- ちょうど1行 ---
    ("対応する行が無い", [row(cfn_property="Runtime")], False),
    ("台帳が空", [], False),
    # --- キーの解決規則（apply_judgements と同じ）---
    # 修飾つきキーはその型の行だけに効く。型が違えば0行になる
    ("修飾つきキーは別の型に効かない", [row(cfn_resource="AWS::Lambda::Version")], False),
    (
        "修飾つきキーは同名の別の型を巻き込まない",
        [row(), row(cfn_resource="AWS::Lambda::Alias")],
        True,
    ),
    # --- 自動で決まる行に判断を書いていたら誤り ---
    ("readOnly行に判断がある", [row(flags="readOnly")], False),
]

# 修飾なしのキーは同名プロパティのどの行にも効く（別表で確かめる）
UNQUALIFIED = {"svc": {"Timeout": J}}
UNQUALIFIED_CASES: list[tuple[str, list[dict], bool]] = [
    ("修飾なしキーが1行に効く", [row()], True),
    (
        "修飾なしキーが2行に効く（修飾し忘れ）",
        [row(), row(cfn_resource="AWS::Lambda::Alias")],
        False,
    ),
]


def main() -> int:
    failures = []
    for table, cases in ((TABLE, CASES), (UNQUALIFIED, UNQUALIFIED_CASES)):
        for name, rows, want_ok in cases:
            _, problems = check(rows, table)
            got_ok = not problems
            if got_ok != want_ok:
                verb = "落としてしまった" if want_ok else "通してしまった"
                failures.append(f"{name}: {verb}（問題 {len(problems)}件）")

    # 判断の効かないサービスの行は無視する（`apply_judgements` と同じ）
    _, problems = check([row(service="other")], TABLE)
    if len(problems) != 1 or "0行" not in problems[0]:
        failures.append(f"判断の無いサービスの行を数えている: {problems}")

    # 項目数の足りない判断を黙って通さない——`zip` は短い方で止まるので、
    # 4項目の判断は note を照合しないまま通る形になりうる
    short = {"svc": {"Function.Timeout": J[:4]}}
    _, problems = check([row()], short)
    if len(problems) != 1 or "4項目" not in problems[0]:
        failures.append(f"項目数の足りない判断を通してしまった: {problems}")

    # 照合した数がちょうど期待どおりか——`>=` に緩めると、判断が消えても
    # 1件も照合せずに緑で通る（番人の一番まずい壊れ方）
    count_cases = [("ちょうど", 10, 10, True), ("減った", 9, 10, False), ("増えた", 11, 10, False)]
    for name, checked, expected, want_ok in count_cases:
        if bool(count_problem(checked, expected)) == want_ok:
            verb = "落としてしまった" if want_ok else "通してしまった"
            failures.append(f"照合件数（{name}）: {verb}")

    for msg in failures:
        print(f"  ! {msg}", file=sys.stderr)
    total = len(CASES) + len(UNQUALIFIED_CASES) + 2 + len(count_cases)
    print(f"判断照合の規則: {total}件 / 失敗 {len(failures)}件")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
