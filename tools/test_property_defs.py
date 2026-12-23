#!/usr/bin/env python3
"""`property_defs.py` の型解析の検査（docs/18 §4.1）。

**拒否の枝は台帳のデータでは通らない**——いま台帳が正しいから。
だからここで壊れた入力を直接与えて、**受け皿へ静かに落ちないこと**を確かめる。

実行:
    python3 tools/test_property_defs.py
"""

from __future__ import annotations

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))

from property_defs import prop_type  # noqa: E402

OK = [
    ("string", "PropType::Scalar(ScalarType::Str)"),
    ("integer", "PropType::Scalar(ScalarType::Int)"),
    ("boolean", "PropType::Scalar(ScalarType::Bool)"),
    ("number", "PropType::Scalar(ScalarType::Num)"),
    ("object", "PropType::Opaque"),
    ("object|string", "PropType::Union"),
    ("VpcConfig", 'PropType::Named("VpcConfig")'),
    ("Tag2", 'PropType::Named("Tag2")'),
    ("array<string>", "PropType::List(&PropType::Scalar(ScalarType::Str))"),
    ("array<Tag>", 'PropType::List(&PropType::Named("Tag"))'),
    ("enum(A,B)", 'PropType::Enum(&["A", "B"])'),
    # 省略つきは列挙にしない（欠けた一覧を「選べる値」として出さない）
    ("enum(A,B…)", "PropType::Scalar(ScalarType::Str)"),
]

# `Named` は最後の受け皿なので、ここが緩いと壊れた台帳が壊れたまま Rust の定義になる
NG = [
    "",  # 空の型
    "enum()",  # 空の列挙
    "enum(A,)",  # 値が空
    "enum(,B)",
    "array<>",  # 要素型が無い
    "array<string",  # 閉じていない
    "1Config",  # 数字始まり
    "Vpc Config",  # 空白
    "Vpc-Config",  # ハイフン
    "Vpc.Config",  # ドット
    "vpc|config",
    "array<array<>>",
]


def main() -> int:
    failures = []
    for raw, want in OK:
        try:
            got = prop_type(raw)
        except SystemExit as e:
            failures.append(f"{raw!r} を拒否してしまった: {e}")
            continue
        if got != want:
            failures.append(f"{raw!r}: {got!r} ≠ {want!r}")
    for raw in NG:
        try:
            got = prop_type(raw)
        except SystemExit:
            continue
        failures.append(f"{raw!r} を受け付けてしまった → {got}")

    for msg in failures:
        print(f"  ! {msg}", file=sys.stderr)
    print(f"型解析: OK {len(OK)}件 / 拒否 {len(NG)}件 / 失敗 {len(failures)}件")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
