#!/usr/bin/env python3
"""判断ソース（`tools/judgements/`）と台帳TSVを突き合わせる（docs/15 §台帳の番人）。

入口の約束（docs/42 §8.2）:
- 入力:   `tools/judgements/`（正本）と `assets/property-ledger.tsv`（生成物）
- 出力:   標準出力に不一致の一覧
- 副作用: ⚠️ **無い**（読むだけ）。ネットワークもAWS資格情報も使わない
- check:  これ自身が check である。終了コード 0=一致 / 1=不一致あり / 2=使い方

**なぜ `property_defs.py --check` では足りないか**（2026-08-04レビュー指摘）:
台帳の正本は `tools/judgements/*.py`、`assets/property-ledger.tsv` は**その生成物**、
`crates/iac_core/src/ledger_generated.rs` は**さらにその生成物**——つまり段が2つある。
`--check` が見るのは **TSV → Rust** の段だけなので、**判断を直してTSVを再生成し忘れる**と
緑のまま通る。実際そうなっていた（`Function.Timeout` / `Function.EphemeralStorage` の
note が判断ソースより古いまま数コミット生き延びた）。ここが **判断 → TSV** の段の番人。

**`.schemas/` は要らない**。あちらは gitignore されていて手元に無いことがあるので、
生スキーマを読む検査にすると「手元では走らない番人」になる——それは番人ではない。
入力はどちらもコミット済みの、判断ソースと台帳TSVだけ。

**キーの解決は `judgements.key_for` を呼ぶ**——生成器（`property_ledger.py`）と
**同じ関数**である（2026-08-04レビュー指摘）。当初は「同じ規則」と書いて**写していた**が、
写した時点で**片方だけ変わりうる**——判断とTSVのずれを見張る道具が、
そこで自分自身のずれを持つ。**番人が嘘をつく**形なので、関数ごと共有する。

使い方:
    python3 tools/judgement_check.py                       # assets/property-ledger.tsv
    python3 tools/judgement_check.py <台帳TSV>             # パス指定（変異テスト用）

終了コード: 0=一致 / 1=不一致あり / 2=使い方"""

from __future__ import annotations

import pathlib
import sys

# `tools/judgements/` を import するために `tools/` をパスへ入れる（property_defs.py と同じ）。
sys.path.insert(0, str(pathlib.Path(__file__).parent))

from judgements import key_for  # noqa: E402  （パスを通した後でないと import できない）

REPO = pathlib.Path(__file__).resolve().parent.parent

# 台帳の列。`property_ledger.py::COLUMNS` と同じ並びで、ここが違えば読み方を誤る。
COLUMNS = [
    "service",
    "cfn_resource",
    "cfn_property",
    "type",
    "flags",
    "sensitivity",
    "state",
    "sim_effect",
    "cdk_prop",
    "cli_flag",
    "note",
]

# 判断のタプル `(state, sim_effect, cdk_prop, cli_flag, note)` が入る列。
JUDGED_COLUMNS = ["state", "sim_effect", "cdk_prop", "cli_flag", "note"]

# `apply_judgements` がスキーマ由来の note の後ろへ判断の note を継ぐときの区切り。
NOTE_SEP = " / "

# 照合した判断の数。これが無いと1件も照合せずに通る——`BY_SERVICE` からサービスが落ちても、
# 判断キーを消しても、`checked` が減るだけで問題は0件になる（判断キーを消すのは「台帳の行を
# 消す」の裏返しで、どちらも黙って通ってはいけない）。判断を増減したら、同じコミットで直す。
#
# 判断の数はプロパティの数より少ない——readOnly の行は生成器が自動で 📥 にするので判断ソースに
# 書かない（書くと止まる）。感度（`SENS`）は readOnly も含む全プロパティに付ける（`J` から
# 作ると抜ける）。1サービスが複数の型に跨るときはキーを「型名.プロパティ」で修飾する。
# サービスごとの内訳と理由は `judgements/<サービス>.py` の冒頭にある。
EXPECTED_JUDGEMENTS = 745


def read_rows(tsv: pathlib.Path) -> list[dict]:
    """台帳TSVを読む。`#` 行と空行は飛ばし、最初の実行が列見出し。"""
    rows: list[dict] = []
    header_seen = False
    for line in tsv.read_text(encoding="utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        cells = line.split("\t")
        if not header_seen:
            if cells != COLUMNS:
                raise SystemExit(f"列が想定と違う: {cells}")
            header_seen = True
            continue
        if len(cells) != len(COLUMNS):
            raise SystemExit(f"列数が合わない行: {cells[:3]}")
        rows.append(dict(zip(COLUMNS, cells)))
    if not rows:
        raise SystemExit("台帳に行が無い")
    return rows


def note_matches(tsv_note: str, judged_note: str) -> bool:
    """note の一致は**2通りだけ**。

    `apply_judgements` は
        `row["note"] = f"{row['note']} / {note}" if row["note"] else note`
    と、**スキーマ由来の note の後ろへ ` / ` で継ぐ**。だから台帳側は

    1. 判断の note **そのもの**（スキーマ由来の note が無かった行）、または
    2. **` / ` ＋ 判断の note で終わる**（継がれた行）

    のどちらか。**前方一致や部分一致で緩めてはいけない**——緩めると、
    今回のずれ（判断側で note を書き足したのに台帳が古い）が**そのまま通る**。
    継ぎ足しは必ず末尾なので、末尾だけを見れば足りる。
    """
    return tsv_note == judged_note or tsv_note.endswith(NOTE_SEP + judged_note)


def note_hint(tsv_note: str, judged_note: str) -> str:
    """note がどこから食い違うかを指す。

    note は数百文字あるので、**全文を2行並べても人は違いを見つけられない**
    （直せない報告は報告ではない）。継ぎ足しは必ず末尾なので**末尾を揃えて**比べ、
    一致が切れた地点の周りだけを抜き出す。
    """
    same = 0
    while (
        same < min(len(tsv_note), len(judged_note))
        and tsv_note[len(tsv_note) - 1 - same] == judged_note[len(judged_note) - 1 - same]
    ):
        same += 1

    def window(s: str) -> str:
        end = len(s) - same
        head = "…" if end > 40 else ""
        return f"{head}{s[max(0, end - 40) : end + 20]}…"

    return f"食い違う手前まで末尾{same}文字は一致\n      判断⇢ {window(judged_note)}\n      台帳⇢ {window(tsv_note)}"


def check(rows: list[dict], by_service: dict | None = None) -> tuple[int, list[str]]:
    """判断ソースと台帳を全件突き合わせる。`(照合した判断の数, 問題)` を返す。

    `by_service` を差し替えられるのは**検査のため**（`tools/test_judgement_check.py`）。
    **拒否の枝は台帳のデータでは通らない**——いま台帳が正しいので、
    「緩めても通ってしまう」形の劣化をデータ側からは見つけられない。
    """
    if by_service is None:
        from judgements import BY_SERVICE

        by_service = BY_SERVICE

    problems: list[str] = []

    # 判断キー → 効いた行。`apply_judgements` の `hits` と同じ数え方で、
    # 「1つの判断キーが複数行に効いている」も「どの行にも効いていない」も拾う。
    hits: dict[tuple[str, str], list[dict]] = {}
    for row in rows:
        table = by_service.get(row["service"])
        if not table:
            continue
        # キーの解決は生成器と同じ関数（`judgements.key_for`）。書き写すと、
        # 規則が片方だけ変わったとき番人が別の行を見る
        key = key_for(table, row["cfn_resource"], row["cfn_property"])
        if key is not None:
            hits.setdefault((row["service"], key), []).append(row)

    checked = 0
    for svc, table in sorted(by_service.items()):
        for key in sorted(table):
            matched = hits.get((svc, key), [])
            # ちょうど1行であること。0行（台帳に無いプロパティ）も、
            # 2行以上（修飾し忘れて別物へ一括適用）も誤り。
            if len(matched) != 1:
                where = ", ".join(f"{r['cfn_resource']}::{r['cfn_property']}" for r in matched)
                problems.append(
                    f"{svc}/{key}: 台帳の{len(matched)}行に対応している（ちょうど1行であること）"
                    + (f" [{where}]" if where else "")
                )
                continue
            row = matched[0]
            if "readOnly" in row["flags"].split("|"):
                # 生成器は自動で決まる行への判断を適用せず問題として報告するので、同じ扱いにする。
                problems.append(
                    f"{svc}/{key}: 自動で決まる行（{row['flags']}）に判断が書かれている"
                )
                continue
            values = table[key]
            if len(values) != len(JUDGED_COLUMNS):
                # `zip` は短い方で黙って止まるので、ここを見ないと
                # 4項目の判断が note を照合しないまま通る
                problems.append(
                    f"{svc}/{key}: 判断が{len(values)}項目（{len(JUDGED_COLUMNS)}項目であること: "
                    f"{'/'.join(JUDGED_COLUMNS)}）"
                )
                continue
            checked += 1
            for col, want in zip(JUDGED_COLUMNS, values):
                got = row[col]
                ok = note_matches(got, want) if col == "note" else got == want
                if not ok:
                    detail = f"      {note_hint(got, want)}\n" if col == "note" else ""
                    problems.append(
                        f"{svc}/{key}: {col} が判断ソースと違う\n"
                        f"{detail}"
                        f"      判断: {want}\n"
                        f"      台帳: {got}"
                    )
    return checked, problems


def count_problem(checked: int, expected: int = EXPECTED_JUDGEMENTS) -> list[str]:
    """照合した数が**ちょうど期待どおり**か（[`EXPECTED_JUDGEMENTS`]）。

    **`>=` にしない**——判断が消えても通ってしまい、
    「1件も照合せずに緑」という番人の一番まずい壊れ方を許す。
    """
    if checked == expected:
        return []
    どちら = "減った" if checked < expected else "増えた"
    return [
        f"照合した判断が{checked}件（期待 {expected}件・{どちら}）"
        f"——判断を増減したなら judgement_check.py の EXPECTED_JUDGEMENTS も同じコミットで直す。"
        f"そうでないなら tools/judgements/ から判断が消えている"
    ]


def main() -> int:
    argv = sys.argv[1:]
    if len(argv) > 1:
        print(__doc__)
        return 2
    tsv = pathlib.Path(argv[0]) if argv else REPO / "assets" / "property-ledger.tsv"
    if not tsv.exists():
        print(f"台帳が無い: {tsv}", file=sys.stderr)
        return 1

    rows = read_rows(tsv)
    checked, problems = check(rows)
    problems += count_problem(checked)
    for msg in problems:
        print(f"  ! {msg}", file=sys.stderr)
    if problems:
        print(
            f"判断ソース照合: {len(problems)}件の不一致（判断は tools/judgements/ が正本。"
            "直したら `python3 tools/property_ledger.py <schema_dir> "
            "assets/property-ledger.tsv` で台帳を作り直す）",
            file=sys.stderr,
        )
        return 1
    print(f"判断ソース照合: {checked}件の判断が台帳と一致（{len(rows)}行）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
