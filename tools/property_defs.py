#!/usr/bin/env python3
"""台帳TSVから Rust のプロパティ定義表を生成する（docs/18 §4・B2）。

入口の約束（docs/42 §8.2）:
- 入力:   `assets/property-ledger.tsv`（行）と `tools/judgements/`（パス単位の感度）
- 出力:   `crates/iac_core/src/ledger_generated.rs`（一時ファイル→`os.replace` で確定）
- 副作用: ⚠️ **上の1ファイルを上書きする**。`--check` のときは**何も書かない**
- check:  `python3 tools/property_defs.py --check <tsv> <rs>`
          ⚠️ **見るのは TSV → Rust の段だけ**（判断→TSV は `judgement_check.py`）

**なぜ `property_ledger.py` に足さず別スクリプトにしたか**（docs/18 §7 からの変更）:
あちらの入力は **CFn Registry の生スキーマ**で、`.schemas/` は **gitignore されている**
（数MBあり再配布の筋も良くない → `.gitignore`）。同居させると Rust 定義を作り直すだけで
**AWSからの再取得が要る**。台帳TSVは正本としてコミットされているので、
**TSV → Rust** を独立した第2段にすれば、取得なしでいつでも再生成できる。

**手で書かない理由は台帳と同じ**——460行を写すと写し間違いを検出できない。

**入力は2つ**: 台帳TSV（行）と `tools/judgements/`（**パス単位の感度**）。
後者は「行にならない判断」——`Listener.DefaultActions[*].AuthenticateOidcConfig.ClientSecret`
のような**子パスの秘密**は行を持たないので、TSVには載らない（docs/17 §6.1a）。
どちらもコミット済みで、**生スキーマは要らない**。

使い方:
    python3 tools/property_defs.py assets/property-ledger.tsv \\
        crates/iac_core/src/ledger_generated.rs

    # 書かずに突き合わせるだけ（再生成し忘れの検出）
    python3 tools/property_defs.py --check assets/property-ledger.tsv \\
        crates/iac_core/src/ledger_generated.rs

⚠️ **`--check` が見るのは TSV → Rust の段だけ**。台帳の正本は `tools/judgements/` で、
TSVはその生成物なので、**判断を直してTSVを再生成し忘れたずれはここでは見つからない**
（実際 `Function.Timeout` の note が数コミット古いまま緑で通っていた）。
**もう1段の番人が `python3 tools/judgement_check.py`**——2つとも通すこと
（どちらも `cargo test --workspace` で走る）。"""

from __future__ import annotations

import difflib
import os
import pathlib
import re
import subprocess
import sys

# `tools/judgements/` を読むために `tools/` を import パスへ入れる。
# 生スキーマは要らない——SENSITIVE_PATHS は手書きの判断で、`property_ledger.py` 側が
# スキーマとの整合を検査済み。
sys.path.insert(0, str(pathlib.Path(__file__).parent))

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

# 台帳の状態記号 → Rust の列挙子（docs/15）
STATE = {
    "✅": "Modeled",
    "📦": "HeldOnly",
    "📥": "ImportOnly",
    "➖": "NotHeld",
}

# state とは別の軸（docs/15）。同じ 📦保持のみ でも、実物では効くが未実装（🔨）なのか、
# 実物でも効かない（➖）のかで UI に出す文言が変わる
SIM_EFFECT = {
    "✅": "Effective",
    "🔨": "NotImplemented",
    "➖": "NoEffect",
}

SENSITIVITY = {
    "normal": "Normal",
    "may-secret": "MaySecret",
    "has-sensitive-child": "HasSensitiveChild",
    "secret": "Secret",
}

SCALARS = {
    "string": "Str",
    "integer": "Int",
    "boolean": "Bool",
    "number": "Num",
}

KNOWN_FLAGS = {"required", "createOnly", "readOnly", "writeOnly", "deprecated"}

# CFnの構造体名。`Named` は解析の最後の受け皿なので、ここを緩めると空文字や壊れた字面が
# 「正当な構造体名」として静かに通る。台帳の構造体名はすべてこの形（実データで確認）。
STRUCT_NAME = re.compile(r"[A-Za-z][A-Za-z0-9]*")


def sensitive_path_rows() -> list[tuple[str, str, str, str]]:
    """`(cfn_type, property, path, sensitivity)` の並び。

    `tools/judgements/<service>.py` の `SENSITIVE_PATHS` は
    `"Listener.DefaultActions": {"[*].AuthenticateOidcConfig.ClientSecret": "secret"}`
    の形で、キーは **`<型の末尾>.<プロパティ>`**。CFnの完全な型名へ戻す。
    """
    from judgements import SENSITIVE_PATHS_BY_SERVICE

    # `Listener` → `AWS::ElasticLoadBalancingV2::Listener` の逆引きを
    # SERVICE_RESOURCES から作る（手で並べない）
    from property_ledger import SERVICE_RESOURCES

    by_short: dict[tuple[str, str], str] = {}
    for service, resource, _ in SERVICE_RESOURCES:
        by_short[(service, resource.rsplit("::", 1)[-1])] = resource

    out: list[tuple[str, str, str, str]] = []
    for service, paths in SENSITIVE_PATHS_BY_SERVICE.items():
        for key, children in paths.items():
            short, _, prop = key.partition(".")
            cfn_type = by_short.get((service, short))
            if cfn_type is None:
                raise SystemExit(
                    f"SENSITIVE_PATHS のキーが対象リソースに無い: {service} {key!r}"
                )
            if not prop:
                raise SystemExit(f"SENSITIVE_PATHS のキーにプロパティが無い: {key!r}")
            for path, sensitivity in children.items():
                if sensitivity not in SENSITIVITY:
                    raise SystemExit(f"未知の感度: {sensitivity!r}（{key} {path}）")
                out.append((cfn_type, prop, path, sensitivity))
    out.sort()
    return out


def sensitive_block() -> str:
    """**パス単位の感度**（docs/17 §6.1a）を Rust の表にする。

    行を持たない判断なので `DEFS` には載らない。**import で子だけを捨てる**のに要る。
    """
    paths = sensitive_path_rows()
    body = "\n".join(
        "    SensitivePath {\n"
        f"        cfn_type: {rust_str(cfn_type)},\n"
        f"        property: {rust_str(prop)},\n"
        f"        path: {rust_str(path)},\n"
        f"        sensitivity: Sensitivity::{SENSITIVITY[sens]},\n"
        "    },"
        for cfn_type, prop, path, sens in paths
    )
    return (
        "\n/// **プロパティの中の子パス**の感度（docs/17 §6.1a）。\n"
        "///\n"
        "/// 行を持たない判断なので `DEFS` には載らない。正本は `tools/judgements/`。\n"
        "/// `[*]` は**リストの全要素**。\n"
        f"pub static SENSITIVE_PATHS: [SensitivePath; {len(paths)}] = [\n"
        + body
        + "\n];\n"
    )


def required_any_block(rows: list[dict]) -> str:
    """**どれか1つが要る組**（CFn の「Required: Conditional」・docs/69）を Rust の表にする。

    行を持たない判断（組は複数の行にまたがる）なので `DEFS` には載らない。正本は `tools/judgements/`。
    ⚠️ **組の中身は台帳の行に在ること**を確かめる——綴りを間違えた組は、黙って「いつも満たされない」になる。
    """
    from judgements import REQUIRED_ANY_BY_SERVICE
    from property_ledger import SERVICE_RESOURCES

    by_short = {(service, resource.rsplit("::", 1)[-1]): resource for service, resource, _ in SERVICE_RESOURCES}
    have = {(r["cfn_resource"], r["cfn_property"]) for r in rows}
    groups: list[tuple[str, tuple[str, ...]]] = []
    for service, by_type in REQUIRED_ANY_BY_SERVICE.items():
        for short, gs in by_type.items():
            cfn_type = by_short.get((service, short))
            if cfn_type is None:
                raise SystemExit(f"REQUIRED_ANY の型が対象リソースに無い: {service} {short!r}")
            for g in gs:
                if len(g) < 2:
                    raise SystemExit(f"REQUIRED_ANY の組は2つ以上（1つなら無条件の必須）: {cfn_type} {g}")
                for prop in g:
                    if (cfn_type, prop) not in have:
                        raise SystemExit(f"REQUIRED_ANY のプロパティが台帳に無い: {cfn_type} {prop!r}")
                groups.append((cfn_type, g))
    groups.sort()
    body = "\n".join(
        f"    RequiredAny {{ cfn_type: {rust_str(t)}, any_of: &[{', '.join(rust_str(x) for x in g)}] }},"
        for t, g in groups
    )
    return (
        "\n/// **どれか1つが要る組**（CFn の「Required: Conditional」・docs/69）。\n"
        "///\n"
        "/// 行を持たない判断なので `DEFS` には載らない。正本は `tools/judgements/`。\n"
        "/// 無条件の必須は `PropFlags::required`（1つだけの組）が持つ。\n"
        f"pub static REQUIRED_ANY: [RequiredAny; {len(groups)}] = [\n" + body + "\n];\n"
    )


def rust_str(s: str) -> str:
    """Rustの文字列リテラルにする。台帳のnoteには `"` も `\\` も来うる。"""
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def prop_type(raw: str) -> str:
    """台帳の `type` 列を `PropType` の式にする（docs/18 §4.1）。

    **`Named` の中身は展開しない**——台帳が1段しか展開していないため。
    展開するのは判断が必要になった項目だけ（docs/17 §4 の opaque 保持と同じ扱い）。

    **解析できない字面は受け皿へ落とさず、生成を止める**（2026-07-31レビュー指摘）。
    `Named("")` や `Named("array<>")` が通ると、**壊れた台帳が壊れたまま
    Rustの定義になる**——静かに通すのが一番まずい。
    """
    if raw in SCALARS:
        return f"PropType::Scalar(ScalarType::{SCALARS[raw]})"
    if raw == "object":
        return "PropType::Opaque"
    if raw == "object|string":
        return "PropType::Union"
    if m := re.fullmatch(r"enum\((.*)\)", raw):
            # 末尾の `…` は台帳側での省略記号。値が欠けたまま列挙型にすると
            # 「選べる値の一覧」として嘘になるので、`Enum` にせず素の文字列扱いへ落とす
        body = m.group(1)
        if body.endswith("…"):
            return "PropType::Scalar(ScalarType::Str)"
        values = body.split(",")
        if not body or any(not v for v in values):
            raise SystemExit(f"列挙の値が空: {raw!r}")
        members = ", ".join(rust_str(v) for v in values)
        return f"PropType::Enum(&[{members}])"
    if m := re.fullmatch(r"array<(.+)>", raw):
        return f"PropType::List(&{prop_type(m.group(1))})"
    # 残りは名前付き構造体（`VpcConfig` など）。ここが最後の受け皿なので、
    # 構造体名の形をしていないものは通さない
    if not STRUCT_NAME.fullmatch(raw):
        raise SystemExit(
            f"型として解析できない: {raw!r}"
            "（スカラー / object / object|string / enum(...) / array<...> /"
            " 英数字の構造体名 のいずれでもない）"
        )
    return f"PropType::Named({rust_str(raw)})"


def rustfmt(text: str) -> str:
    """`rustfmt` を通す。

    **通さないと `--check` が使い物にならない**——生成直後の字面と
    `cargo fmt --all` 後の字面が違うので、整形しただけで「ずれている」と言い出す。
    生成側で整形まで済ませておけば、**ディスク上の姿が唯一の正解**になる。

    **rustfmt が無ければ落とす**（整形なしで書かない）。整形されていない生成物が
    混ざると `--check` が壊れ、**再生成し忘れの検出という目的そのものが死ぬ**。
    """
    try:
        r = subprocess.run(
            ["rustfmt", "--edition", "2024", "--emit", "stdout"],
            input=text,
            capture_output=True,
            # Windowsの既定コードページに引きずられない（絵文字と日本語を通す）
            encoding="utf-8",
        )
    except OSError as e:
        raise SystemExit(
            f"rustfmt を実行できない: {e}\n"
            "整形せずに書くと --check が常にずれるので、ここで止める"
        ) from e
    if r.returncode != 0:
        raise SystemExit(f"rustfmt が失敗した:\n{r.stderr}")
    return r.stdout


def flags_expr(raw: str) -> str:
    parts = [p for p in raw.split("|") if p]
    unknown = [p for p in parts if p not in KNOWN_FLAGS]
    if unknown:
        raise SystemExit(f"未知のフラグ: {unknown}（台帳: {raw!r}）")
    fields = [
        ("required", "required"),
        ("create_only", "createOnly"),
        ("read_only", "readOnly"),
        ("write_only", "writeOnly"),
        ("deprecated", "deprecated"),
    ]
    body = ", ".join(f"{rs}: {str(cfn in parts).lower()}" for rs, cfn in fields)
    return f"PropFlags {{ {body} }}"


def element_block(tsv: pathlib.Path) -> str:
    """**要素スキーマ表 → `ELEMENT_FIELDS`**（docs/38 §5.2）。

    ⚠️ **同じ1コマンドに畳む**——別スクリプトにすると
    「どちらを走らせ忘れたか」が増える（`--check` も同じ理由で1回で済ませる）。

    ⚠️ **並びは `(cfn_type, element, field)`**——Rust 側が `partition_point` で
    引くので、**並んでいることが前提**である。
    """
    rows: list[tuple[str, str, str, str, str]] = []
    header_seen = False
    for line in tsv.read_text(encoding="utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        cells = line.split("\t")
        if not header_seen:
            if cells != ["cfn_resource", "element_type", "field", "required", "type"]:
                raise SystemExit(f"要素スキーマの列が想定と違う: {cells}")
            header_seen = True
            continue
        if len(cells) != 5:
            raise SystemExit(f"要素スキーマの列数が合わない: {cells[:3]}")
        rows.append(tuple(cells))  # type: ignore[arg-type]
    # 生成側が並べているが、ここでも確かめる——並んでいないと
    # Rust の `partition_point` が静かに間違った範囲を返す
    if rows != sorted(rows):
        raise SystemExit("要素スキーマが並んでいない（partition_point の前提が崩れる）")
    body = [
        "    ElementField {{ cfn_type: {}, element: {}, field: {}, required: {}, ty: {} }},".format(
            rust_str(r[0]), rust_str(r[1]), rust_str(r[2]),
            "true" if r[3] == "required" else "false", rust_str(r[4]),
        )
        for r in rows
    ]
    return (
        "\n/// **ネスト型の中身**（`assets/element-schema.tsv` から生成）。\n"
        "///\n"
        "/// ⚠️ **`(cfn_type, element, field)` で昇順**——`partition_point` で引く前提。\n"
        "/// ⚠️ **要素型の名前は一意ではない**ので、**必ず `cfn_type` と組で引く**\n"
        "/// （docs/38 §3.3・`EphemeralStorage` が Lambda と ECS で違う）。\n"
        f"pub static ELEMENT_FIELDS: [ElementField; {len(rows)}] = [\n"
        + "\n".join(body)
        + "\n];\n"
    )


def main() -> int:
    argv = sys.argv[1:]
    # `--check` は書かずに突き合わせるだけ。生成物がコミット済みの台帳と
    # ずれていたら1で落ちる（再生成し忘れの検出をCI/手元のどちらでもできる）
    check_only = "--check" in argv
    argv = [a for a in argv if a != "--check"]
    if len(argv) != 2:
        print(__doc__)
        return 2
    tsv = pathlib.Path(argv[0])
    out = pathlib.Path(argv[1])

    rows = []
    header_seen = False
    for line in tsv.read_text(encoding="utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        cells = line.split("\t")
        if not header_seen:
            if cells != COLUMNS:
                print(f"列が想定と違う: {cells}", file=sys.stderr)
                return 1
            header_seen = True
            continue
        if len(cells) != len(COLUMNS):
            print(f"列数が合わない行: {cells[:3]}", file=sys.stderr)
            return 1
        rows.append(dict(zip(COLUMNS, cells)))
    if not rows:
        print("台帳に行が無い", file=sys.stderr)
        return 1

    # `(cfn_resource, cfn_property)` で整列する。Rust側が二分探索で引き、
    # 並んでいること自体をテストで固定する（線形探索へ静かに劣化させない）
    rows.sort(key=lambda r: (r["cfn_resource"], r["cfn_property"]))

    seen: set[tuple[str, str]] = set()
    for r in rows:
        key = (r["cfn_resource"], r["cfn_property"])
        if key in seen:
            print(f"同じ (型, プロパティ) が2行ある: {key}", file=sys.stderr)
            return 1
        seen.add(key)
        for col, table in (
            ("state", STATE),
            ("sensitivity", SENSITIVITY),
            ("sim_effect", SIM_EFFECT),
        ):
            if r[col] not in table:
                print(f"未知の {col}: {r[col]!r}（{key}）", file=sys.stderr)
                return 1

    body = []
    for r in rows:
        body.append(
            "    PropertyDef {\n"
            f"        cfn_type: {rust_str(r['cfn_resource'])},\n"
            f"        name: {rust_str(r['cfn_property'])},\n"
            f"        service: {rust_str(r['service'])},\n"
            f"        ty: {prop_type(r['type'])},\n"
            f"        flags: {flags_expr(r['flags'])},\n"
            f"        state: State::{STATE[r['state']]},\n"
            f"        sim_effect: SimEffect::{SIM_EFFECT[r['sim_effect']]},\n"
            f"        sensitivity: Sensitivity::{SENSITIVITY[r['sensitivity']]},\n"
            f"        cdk_prop: {rust_str(r['cdk_prop'])},\n"
            f"        cli_flag: {rust_str(r['cli_flag'])},\n"
            f"        note: {rust_str(r['note'])},\n"
            "    },"
        )

    text = (
        "//! **生成物**。手で編集しない（docs/18 §4・B2）。\n"
        "//!\n"
        "//! 再生成:\n"
        "//! ```text\n"
        "//! python3 tools/property_defs.py assets/property-ledger.tsv \\\n"
        "//!     crates/iac_core/src/ledger_generated.rs\n"
        "//! ```\n"
        "//!\n"
        "//! 台帳とずれていないかの確認（書き込まない）:\n"
        "//! ```text\n"
        "//! python3 tools/property_defs.py --check assets/property-ledger.tsv \\\n"
        "//!     crates/iac_core/src/ledger_generated.rs\n"
        "//! ```\n"
        "//!\n"
        "//! 正本は `assets/property-ledger.tsv`（さらにその正本は `tools/judgements/`）。\n"
        "//! **ここを直しても台帳は変わらず、次の生成で消える**。\n"
        "\n"
        "use super::ledger::{\n"
        "    ElementField, PropFlags, PropType, PropertyDef, RequiredAny, ScalarType, Sensitivity,\n"
        "    SensitivePath, SimEffect, State,\n"
        "};\n"
        "\n"
        "/// 台帳の全プロパティ。**`(cfn_type, name)` で昇順**（二分探索の前提）。\n"
        f"pub static DEFS: [PropertyDef; {len(rows)}] = [\n"
        + "\n".join(body)
        + "\n];\n"
        + sensitive_block()
        + required_any_block(rows)
        # 要素スキーマも同じ生成物へ（docs/38 §5.2）——走らせ忘れを増やさず、`--check` も1回で済む
        + element_block(tsv.with_name("element-schema.tsv"))
    )

    text = rustfmt(text)

    summary = f"{len(rows)}件 / {len(set(r['cfn_resource'] for r in rows))}リソース型"
    if check_only:
        current = out.read_text(encoding="utf-8") if out.exists() else ""
        if current == text:
            print(f"{out}: 台帳と一致（{summary}）")
            return 0
        print(f"{out} が台帳とずれている（再生成し忘れ？）", file=sys.stderr)
        for line in difflib.unified_diff(
            current.splitlines(), text.splitlines(), "現在", "台帳から生成", lineterm="", n=1
        ):
            print(f"  {line}", file=sys.stderr)
        return 1

    # 一時ファイルへ書いてから差し替える。途中で落ちても半分だけ書けた生成物を残さない
    tmp = out.with_name(out.name + f".tmp{os.getpid()}")
    try:
        tmp.write_text(text, encoding="utf-8")
        os.replace(tmp, out)
    finally:
        tmp.unlink(missing_ok=True)
    print(f"{out}: {summary}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
