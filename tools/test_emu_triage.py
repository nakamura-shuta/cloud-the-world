#!/usr/bin/env python3
"""tools/emu/triage.py と deploy.py の判定を、合成した結果で確かめる（docs/69 §10）。

⚠️ Docker もエミュレーターも Rust のビルドも使わない——`tools/check.sh all` から走る。
2026-11-16 の Codex レビュー指摘5件のうち、ここで再現できる4件（1〜4）を固定する。
指摘5（loop.sh が台帳エラーで 2 を返す）は loop.sh の分岐で、ここでは triage.py が 2 を返すことまでを見る。
"""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TRIAGE = ROOT / "tools" / "emu" / "triage.py"
HEADER = "id\tkind\ttype\treason_regex\tcase_regex\tclass\tevidence\tchecked\tstatus\ttest\texpect_warn\tnote\n"
EV = "https://docs.aws.amazon.com/x\t2026-11-16"
FAILED: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    print(("✓ " if ok else "✗ ") + name + ("" if ok else f" — {detail}"))
    if not ok:
        FAILED.append(name)


def results(cases: list[dict]) -> dict:
    return {"run_id": "x", "conditions": {"入力": "manifest"}, "cases": cases}


def lam(reason="requires the Code property", result="拒否", warned=()):
    return {"id": "1-palette/lambda", "system": "1", "stack_status": "CREATE_FAILED",
            "diagnostics": [{"logical_id": "Fn1", "kind": k, "detail": d} for k, d in warned],
            "resources": {"Fn1": {"type": "AWS::Lambda::Function", "result": result, "reason": reason}}}


def triage(tmp: Path, run: dict, prev: dict | None, rows: str, session="s1", prev_triage: dict | None = None):
    rd = tmp / "run"
    rd.mkdir(parents=True, exist_ok=True)
    (rd / "results.json").write_text(json.dumps(run, ensure_ascii=False), encoding="utf-8")
    args = [sys.executable, str(TRIAGE), "--run", str(rd), "--registry", str(tmp / "t.tsv")]
    if prev is not None:
        pd = tmp / "prev"
        pd.mkdir(parents=True, exist_ok=True)
        (pd / "results.json").write_text(json.dumps(prev, ensure_ascii=False), encoding="utf-8")
        if prev_triage is not None:
            (pd / "triage.json").write_text(json.dumps(prev_triage, ensure_ascii=False), encoding="utf-8")
        args += ["--prev", str(pd)]
    (tmp / "t.tsv").write_text(HEADER + rows, encoding="utf-8")
    p = subprocess.run(args, capture_output=True, text=True, env={**os.environ, "EMU_SESSION": session})
    tj = rd / "triage.json"
    return p.returncode, (json.loads(tj.read_text(encoding="utf-8")) if tj.exists() and p.returncode != 2 else None)


def main() -> int:
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)

        # --- い を直したら、拒否が残っても警告が出ていれば回帰ではない ---
        row_i = f"i1\t拒否\tAWS::Lambda::Function\trequires the Code\t\tい\t{EV}\t修正済\ttest_x\tmissing_required:Code\t\n"
        rc, j = triage(tmp / "a", results([lam(warned=[("missing_required", "Code")])]), None, row_i)
        check("い 修正済＋期待の警告あり → 回帰でない", rc != 3 and j["regressions"] == 0, f"rc={rc} {j}")
        rc, j = triage(tmp / "b", results([lam()]), None, row_i)
        check("い 修正済＋警告なし → 回帰", rc == 3 and j["regressions"] == 1, f"rc={rc} {j}")
        row_a = f"a1\t拒否\tAWS::Lambda::Function\trequires the Code\t\tあ\t{EV}\t修正済\ttest_x\t\t\n"
        rc, j = triage(tmp / "c", results([lam(warned=[("missing_required", "Code")])]), None, row_a)
        check("あ 修正済が再び出る → 回帰（警告の有無に関わらず）", rc == 3, f"rc={rc}")
        row_u = f"u1\t拒否\tAWS::Lambda::Function\trequires the Code\t\tう\t{EV}\t記録のみ\t\t\t\n"
        rc, j = triage(tmp / "d", results([lam()]), None, row_u)
        check("う 記録のみ → 回帰でも次の1件でもない", rc == 0 and j["next"] is None, f"rc={rc} {j and j['next']}")

        # --- 未知の型によるテンプレート拒否は、名指しされた型にだけ付く ---
        spec = importlib.util.spec_from_file_location("emu_deploy", ROOT / "tools" / "emu" / "deploy.py")
        deploy = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(deploy)
        tpl = tmp / "tpl.json"
        tpl.write_text(json.dumps({"Resources": {"Q": {"Type": "AWS::SQS::Queue"},
                                                 "F": {"Type": "AWS::SomeFuture::Service"}}}), encoding="utf-8")
        err = "An error occurred (ValidationError): Template format error: Unrecognized resource types: [AWS::SomeFuture::Service]"
        deploy.aws = lambda env, *a: (254, None, err)
        (tmp / "case").mkdir()
        out = deploy.run_case({}, {"file": str(tpl)}, "s", tmp / "case", 1)
        check("未知の型だけがテンプレート拒否", out["resources"]["F"]["result"] == deploy.TEMPLATE_REJECTED, str(out))
        check("同居する SQS は未到達", out["resources"]["Q"]["result"] == deploy.UNREACHED, str(out))
        case = {"id": "3-fixture/unknown", "system": "3", "stack_status": out["stack_status"],
                "stack_reason": out["stack_reason"], "resources": out["resources"], "diagnostics": []}
        rc, j = triage(tmp / "e", results([case]), None, "")
        check("テンプレート拒否はケースに1件", j and sum(j["counts"].values()) == 1, f"{j and j['counts']}")

        # --- 同じ論理IDで理由が変われば、解消1・新規1 ---
        rc, j = triage(tmp / "f", results([lam("requires the Role property")]), results([lam()]), "")
        md = (tmp / "f" / "run" / "triage.md").read_text(encoding="utf-8")
        check("理由の変化が新規・解消に出る", "新規: 1 件 ／ 解消: 1 件" in md, md.splitlines()[4] if md else "")

        # --- 進展なしの連続は同じセッションの中だけ ---
        nxt = {"class": "未分類", "row": "", "kind": "拒否", "type": "AWS::Lambda::Function",
               "reason": "requires the Code property"}
        prev_tj = {"next": nxt, "same_next_streak": 1, "session": "s1"}
        rc, j = triage(tmp / "g", results([lam()]), results([lam()]), "", "s1", prev_tj)
        check("同じセッションで同じ次の1件 → 連続が増える", j["same_next_streak"] == 2, str(j and j["same_next_streak"]))
        rc, j = triage(tmp / "h", results([lam()]), results([lam()]), "", "s2", prev_tj)
        check("新しいセッションでは連続を持ち越さない", j["same_next_streak"] == 0, str(j and j["same_next_streak"]))

        # --- 最終状態は list-stack-resources が正本（イベントが欠けても誤判定しない）---
        tpl2 = tmp / "tpl2.json"
        tpl2.write_text(json.dumps({"Resources": {"Alb": {"Type": "AWS::ElasticLoadBalancingV2::LoadBalancer"}}}), encoding="utf-8")

        def fake(env, *a):
            op = a[1] if len(a) > 1 else ""
            if op == "create-stack":
                return 0, {}, ""
            if op == "describe-stacks":
                return 0, {"Stacks": [{"StackStatus": "CREATE_COMPLETE"}]}, ""
            if op == "describe-stack-events":
                return 0, {"StackEvents": []}, ""  # ⚠️ イベントが1件も無い
            if op == "list-stack-resources":
                return 0, {"StackResourceSummaries": [{"LogicalResourceId": "Alb", "ResourceStatus": "CREATE_COMPLETE"}]}, ""
            return 0, {}, ""
        deploy.aws = fake
        (tmp / "case2").mkdir()
        out = deploy.run_case({}, {"file": str(tpl2)}, "s", tmp / "case2", 1)
        check("イベントが欠けても、最終状態が完了なら成功", out["resources"]["Alb"]["result"] == deploy.OK, str(out["resources"]))

        calls = {"describe": 0}

        def fake_delete(env, *a):
            if a[1] == "describe-stacks":
                calls["describe"] += 1
                if calls["describe"] == 1:
                    return 0, {"Stacks": [{"StackStatus": "DELETE_FAILED"}]}, ""
                return 254, None, "does not exist"
            return 0, {}, ""
        deploy.aws = fake_delete
        deploy.time.sleep = lambda *_: None
        got = deploy.cleanup({}, "s")
        check("1回目の削除が落ちたら、1回だけやり直す", got == "DELETE_COMPLETE（再試行で）", got)

        # --- 同じ資源の別の警告を「対応あり」と数えない ---
        spec_t = importlib.util.spec_from_file_location("emu_triage", TRIAGE)
        tri = importlib.util.module_from_spec(spec_t)
        spec_t.loader.exec_module(tri)
        rds = "1 validation error detected: Value null at 'dBInstanceClass' failed to satisfy constraint"
        got = tri.related(rds, ["diagnostic:DbSubnetGroupDefaulted:既定の DB subnet group に依存"])
        check("RDS: DBInstanceClass の拒否に Subnet Group の警告 → 対応なし", got == "なし", got)
        got = tri.related('"AWS::Lambda::Function requires the Code property"', ["missing_required:Code"])
        check("Lambda: Code の拒否に Code の欠落警告 → 対応あり", got == "あり", got)
        got = tri.related("Value null at 'name' failed", ["missing_required:TopicName"])
        check("name と TopicName を取り違えない → 対応なし", got == "なし", got)
        got = tri.related("cloud-the-world-sns-demo already exists", ["missing_required:Code"])
        check("理由からプロパティが読めない → 不明", got == "不明", got)

        # --- 台帳の誤りは終了コード 2（loop.sh はそれで止まる）---
        bad = "x\t拒否\t*\t.\t\tい\t\t\t未着手\t\t\t\n"
        rc, _ = triage(tmp / "i", results([lam()]), None, bad)
        check("裏付けの無い い は台帳の誤り（2）", rc == 2, f"rc={rc}")
        bad = f"x\t拒否\t*\t.\t\tい\t{EV}\t修正済\ttest_x\t\t\n"
        rc, _ = triage(tmp / "j", results([lam()]), None, bad)
        check("い の修正済に expect_warn が無い → 2", rc == 2, f"rc={rc}")

        # --- 入 は fixture に絞る（盤面由来の同じ拒否を覆い隠さない）---
        bad = f"x\t拒否\t*\t.\t\t入\t{EV}\t記録のみ\t\t\t\n"
        rc, _ = triage(tmp / "k", results([lam()]), None, bad)
        check("case_regex の無い 入 → 2", rc == 2, f"rc={rc}")
        ok = f"x\t拒否\t*\t.\tsns-demo\t入\t{EV}\t記録のみ\t\t\t\n"
        rc, j = triage(tmp / "l", results([lam()]), None, ok)
        check("別のケースには 入 を当てない → 未分類のまま", j and j["counts"].get("未分類") == 1, f"{j and j['counts']}")

    print(f"{'失敗 ' + str(len(FAILED)) + ' 件' if FAILED else 'すべて通過'}")
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main())
