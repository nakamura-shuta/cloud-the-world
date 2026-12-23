#!/usr/bin/env python3
"""CFn テンプレートをエミュレーターへ1本ずつ流し、結果表を作る（docs/69 §3・§4）。

    python3 tools/emu/deploy.py --system fixture assets/fixtures
    python3 tools/emu/deploy.py --system export .sandbox/emu-export/<dir>   # manifest.json があれば読む

⚠️ 安全のための約束（docs/69 §3）:
- 子プロセスの環境から実 AWS の資格情報・プロファイルを全部外し、エミュレーターの物だけを入れる。
- 最初に STS で Account が 000000000000 であることを確かめ、違えば何もせず止める。
- 消すのは、この実行で作ったスタック（名前に実行IDを含む）だけ。

入力ディレクトリに manifest.json があれば、それを一覧の正本にする（Rust の書き出し入口が書く）:
    [{"id": "...", "file": "x.json" | null, "export_error": "..." | null, "diagnostics": [...]}]
file が null のケースは「書き出し不可」として結果に残す（エミュレーターへは流さない）。
"""
from __future__ import annotations

import argparse
import csv
import datetime as dt
import hashlib
import json
import os
import re
import subprocess
import sys
import time
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LEDGER = ROOT / "assets" / "property-ledger.tsv"
EMU_ACCOUNT = "000000000000"
AZ = re.compile(r'"((?:[a-z]{2}-)+[a-z]+-\d)[a-z]"')

# 結果の語（docs/69 §4）。スタックの失敗を全リソースの拒否に置き換えない
OK, REJECTED, UNREACHED, TEMPLATE_REJECTED, TIMEOUT, NOT_EXPORTED = (
    "成功", "拒否", "未到達", "テンプレート拒否", "タイムアウト", "書き出し不可")


def emu_env(port: int, region: str) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("AWS_")}
    d = Path.home() / ".aws" / "emulator" / str(port)
    env.update({
        "AWS_ENDPOINT_URL": f"https://127.0.0.1:{port}",
        "AWS_SHARED_CREDENTIALS_FILE": str(d / "emulator_credentials"),
        "AWS_CONFIG_FILE": str(d / "config"),
        "AWS_CA_BUNDLE": str(d / "ca.pem"),
        "AWS_EC2_METADATA_DISABLED": "true",
        "AWS_DISABLE_HOST_PREFIX_INJECTION": "true",
        "AWS_REGION": region,
        "AWS_DEFAULT_REGION": region,
        "AWS_PAGER": "",
    })
    return env


def aws(env, *args) -> tuple[int, dict | None, str]:
    p = subprocess.run(["aws", *args, "--output", "json"], capture_output=True, text=True, env=env)
    try:
        body = json.loads(p.stdout) if p.stdout.strip() else None
    except json.JSONDecodeError:
        body = {"raw": p.stdout}
    return p.returncode, body, p.stderr.strip()


def sh(*cmd) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, cwd=ROOT, timeout=60).stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        return ""


def ledger_types() -> list[str]:
    rows = [r for r in csv.reader(LEDGER.open(encoding="utf-8"), delimiter="\t")
            if r and not r[0].startswith("#")]
    col = rows[0].index("cfn_resource")
    return sorted({r[col] for r in rows[1:] if len(r) > col and r[col].startswith("AWS::")})


def pick_region(text: str, fixed: str | None, declared: str | None) -> tuple[str, str]:
    """リージョンを決める。順は 指定 > AZ の字面 > manifest（ミッションの既定）> 既定。

    AZ を見るのは、us-east-1 のまま流すと東京の AZ が拒否されたため（2026-11-13）。
    """
    if fixed:
        return fixed, "指定"
    found = sorted(set(AZ.findall(text)))
    if len(found) == 1:
        return found[0], "AZ"
    if len(found) > 1:
        return found[0], "AZ が複数（" + ",".join(found) + "）"
    if declared:
        return declared, "manifest"
    return "ap-northeast-1", "既定"


def collect_cases(inputs: list[str]) -> list[dict]:
    cases = []
    for raw in inputs:
        p = Path(raw)
        if p.is_dir() and (p / "manifest.json").exists():
            for e in json.loads((p / "manifest.json").read_text(encoding="utf-8")):
                cases.append({**e, "file": str(p / e["file"]) if e.get("file") else None, "from_manifest": True})
        elif p.is_dir():
            for f in sorted(p.rglob("*.json")):
                cases.append({"id": str(f.relative_to(p).with_suffix("")), "file": str(f)})
        else:
            cases.append({"id": p.stem, "file": str(p)})
    return cases


def run_case(env, case: dict, stack: str, cdir: Path, wait: int) -> dict:
    tpl = json.loads(Path(case["file"]).read_text(encoding="utf-8"))
    resources = {k: v.get("Type", "?") for k, v in tpl.get("Resources", {}).items()}
    out = {"stack": stack, "resources": {}}

    rc, body, err = aws(env, "cloudformation", "create-stack", "--stack-name", stack,
                        "--template-body", "file://" + case["file"],
                        "--capabilities", "CAPABILITY_IAM", "CAPABILITY_NAMED_IAM", "CAPABILITY_AUTO_EXPAND",
                        "--on-failure", "DO_NOTHING")
    (cdir / "create-stack.json").write_text(json.dumps({"rc": rc, "body": body, "stderr": err},
                                                       ensure_ascii=False, indent=1), encoding="utf-8")
    if rc:
        out["stack_status"] = TEMPLATE_REJECTED
        out["stack_reason"] = err[-600:]
        # 名指しされた型だけをテンプレート拒否にする——未知の型1つで全体が拒否されても、
        # 同居する SQS は拒否されたのではなく「作られなかった」
        named = {x.strip() for m in re.findall(r"Unrecognized resource types: \[([^\]]*)\]", err) for x in m.split(",")}
        for lid, t in resources.items():
            hit = t in named or not named  # 型が読めない拒否は、全体の拒否として残す
            out["resources"][lid] = {"type": t, "result": TEMPLATE_REJECTED if hit else UNREACHED,
                                     "reason": out["stack_reason"] if hit else "テンプレート全体が拒否された"}
        return out

    t0, status = time.time(), "?"
    while time.time() - t0 < wait:
        rc, body, err = aws(env, "cloudformation", "describe-stacks", "--stack-name", stack)
        if rc:
            status = "DESCRIBE_ERROR"
            break
        status = body["Stacks"][0]["StackStatus"]
        if not status.endswith("IN_PROGRESS"):
            break
        time.sleep(2)
    else:
        status = TIMEOUT
    out["stack_status"], out["seconds"] = status, round(time.time() - t0, 1)

    rc, events, _ = aws(env, "cloudformation", "describe-stack-events", "--stack-name", stack)
    (cdir / "events.json").write_text(json.dumps(events, ensure_ascii=False, indent=1), encoding="utf-8")
    latest = {}
    for ev in (events or {}).get("StackEvents", []):  # 新しい順に並ぶ——最初に見たものが最新
        latest.setdefault(ev["LogicalResourceId"], ev)
    # 最終状態の正本は list-stack-resources——イベントだけだと、完了したスタックの ALB・EC2 を
    # 「未到達」と誤判定した（2026-11-16）。イベントは理由を読むためだけに使う
    rc, listed, _ = aws(env, "cloudformation", "list-stack-resources", "--stack-name", stack)
    (cdir / "resources.json").write_text(json.dumps(listed, ensure_ascii=False, indent=1), encoding="utf-8")
    final = {r["LogicalResourceId"]: r for r in (listed or {}).get("StackResourceSummaries", [])}

    for lid, t in resources.items():
        ev = latest.get(lid)
        st = final[lid]["ResourceStatus"] if lid in final else (ev.get("ResourceStatus", "") if ev else "")
        reason = (final.get(lid, {}).get("ResourceStatusReason") or "") or (ev.get("ResourceStatusReason", "") if ev else "")
        if st == "CREATE_COMPLETE":
            res = OK
        elif status == TIMEOUT and (not st or st.endswith("IN_PROGRESS")):
            res = TIMEOUT
        elif not st or "cancel" in reason.lower() or st.endswith("IN_PROGRESS"):
            res = UNREACHED  # 依存先の失敗で作られなかった——⛔ 拒否と数えない
        else:
            res = REJECTED
        out["resources"][lid] = {"type": t, "result": res, "status": st, "reason": reason}
    return out


def cleanup(env, stack: str) -> str:
    """消す。⚠️ 1回目が DELETE_FAILED なら1回だけやり直す（2026-11-16）——
    エミュレーターでは Subnet の「依存が残っている」で1回目が落ち、少し後なら消えた。やり直したことは結果に残す。"""
    for attempt in (1, 2):
        aws(env, "cloudformation", "delete-stack", "--stack-name", stack)
        st = "DELETE_TIMEOUT"
        for _ in range(30):
            rc, body, err = aws(env, "cloudformation", "describe-stacks", "--stack-name", stack)
            if rc:  # 消えると describe が「存在しない」で失敗する
                st = "DELETE_COMPLETE"
                break
            st = body["Stacks"][0]["StackStatus"]
            if st in ("DELETE_COMPLETE", "DELETE_FAILED"):
                break
            time.sleep(2)
        if st != "DELETE_FAILED":
            return st if attempt == 1 else f"{st}（再試行で）"
        time.sleep(3)
    return "DELETE_FAILED（再試行でも）"


def summarize(run: dict, ledger: list[str]) -> str:
    lines = [f"# エミュレーター測定 {run['run_id']}", "",
             "| 条件 | 値 |", "|---|---|"]
    for k, v in run["conditions"].items():
        lines.append(f"| {k} | {v} |")
    lines += ["", "## ケース別", "", "| ケース | 系統 | リージョン | スタック | 成功 | 拒否 | 未到達 | 他 |", "|---|---|---|---|---:|---:|---:|---:|"]
    by_type: dict[str, Counter] = defaultdict(Counter)
    reasons: dict[str, Counter] = defaultdict(Counter)
    for c in run["cases"]:
        cnt = Counter(r["result"] for r in c.get("resources", {}).values())
        other = sum(v for k, v in cnt.items() if k not in (OK, REJECTED, UNREACHED))
        lines.append(f"| {c['id']} | {c['system']} | {c.get('region', '')} | {c.get('stack_status', NOT_EXPORTED)} "
                     f"| {cnt[OK]} | {cnt[REJECTED]} | {cnt[UNREACHED]} | {other} |")
        for r in c.get("resources", {}).values():
            by_type[r["type"]][r["result"]] += 1
            if r["result"] == REJECTED:
                reasons[r["type"]][re.sub(r"\s*\(RequestToken.*", "", r["reason"])[:160]] += 1
    measured = [t for t in ledger if by_type.get(t)]
    lines += ["", f"## 型別（台帳 {len(ledger)} 型のうち実測 {len(measured)} 型）", "",
              "| 型 | 台帳 | 成功 | 拒否 | 未到達 | テンプレート拒否 | タイムアウト |", "|---|---|---:|---:|---:|---:|---:|"]
    for t in sorted(set(ledger) | set(by_type)):
        c = by_type.get(t)
        if not c:
            lines.append(f"| {t} | ✓ | 未測定 | | | | |")
            continue
        lines.append(f"| {t} | {'✓' if t in ledger else '—'} | {c[OK]} | {c[REJECTED]} | {c[UNREACHED]} "
                     f"| {c[TEMPLATE_REJECTED]} | {c[TIMEOUT]} |")
    lines += ["", "## 拒否の理由（型別・件数）", ""]
    for t in sorted(reasons):
        for why, n in reasons[t].most_common():
            lines.append(f"- `{t}` ×{n}: {why}")
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("inputs", nargs="+")
    ap.add_argument("--system", default="?", help="manifest に系統が無いときの入力系統の名前")
    ap.add_argument("--region", help="固定するリージョン。省略時は AZ の字面から決める")
    ap.add_argument("--port", type=int, default=int(os.environ.get("EMU_PORT", "9297")))
    ap.add_argument("--wait", type=int, default=180, help="1スタックの待ち上限（秒）")
    ap.add_argument("--out-root", default=str(ROOT / ".sandbox" / "emu"))
    a = ap.parse_args()

    probe = emu_env(a.port, "ap-northeast-1")
    rc, ident, err = aws(probe, "sts", "get-caller-identity")
    if rc or not ident or ident.get("Account") != EMU_ACCOUNT:
        print(f"⛔ エミュレーターに繋がっていない（Account={ident and ident.get('Account')}）。何もせず止める。{err[-300:]}",
              file=sys.stderr)
        return 2

    run_id = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = Path(a.out_root) / run_id
    out.mkdir(parents=True, exist_ok=False)  # ⛔ 前回の結果を上書きしない
    ledger = ledger_types()
    run = {"run_id": run_id, "conditions": {
        "revision": sh("jj", "log", "-r", "@-", "--no-graph", "-T", "commit_id.short()") or "?",
        "作業差分": "あり" if sh("jj", "diff", "--summary") else "なし",
        "エミュレーター": sh("docker", "exec", os.environ.get("EMU_CONTAINER", "aws-emulator"),
                          "aws-emulator", "--version").splitlines()[:1] or ["?"],
        "aws-cli": sh("aws", "--version") or "?",
        "cfn-lint": sh("cfn-lint", "--version") or "未導入",
        "系統": a.system,
        "入力": "manifest" if any((Path(i) / "manifest.json").exists() for i in a.inputs) else "files",
        "入力元": ", ".join(a.inputs),
        "台帳の型数": len(ledger),
    }, "cases": []}
    run["conditions"]["エミュレーター"] = run["conditions"]["エミュレーター"][0]

    for n, case in enumerate(collect_cases(a.inputs), 1):
        cid = case["id"]
        cdir = out / "cases" / re.sub(r"[^A-Za-z0-9._-]", "_", cid)
        cdir.mkdir(parents=True)
        rec = {"id": cid, "system": case.get("system") or a.system, "file": case.get("file"),
               "export_error": case.get("export_error"), "diagnostics": case.get("diagnostics", [])}
        if not case.get("file"):
            rec["stack_status"] = NOT_EXPORTED
            run["cases"].append(rec)
            print(f"[{n}] {cid}: {NOT_EXPORTED}", flush=True)
            continue
        text = Path(case["file"]).read_text(encoding="utf-8")
        rec["sha256"] = hashlib.sha256(text.encode()).hexdigest()[:16]
        rec["region"], rec["region_source"] = pick_region(text, a.region, case.get("region"))
        env = emu_env(a.port, rec["region"])
        stack = f"emu-{run_id}-{n:03d}"
        rec.update(run_case(env, case, stack, cdir, a.wait))
        if rec["stack_status"] != TEMPLATE_REJECTED:
            rec["cleanup"] = cleanup(env, stack)
        cnt = Counter(r["result"] for r in rec["resources"].values())
        print(f"[{n}] {cid}: {rec['stack_status']} {dict(cnt)}", flush=True)
        run["cases"].append(rec)

    (out / "results.json").write_text(json.dumps(run, ensure_ascii=False, indent=1), encoding="utf-8")
    (out / "summary.md").write_text(summarize(run, ledger), encoding="utf-8")
    print(f"結果: {out / 'summary.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
