#!/usr/bin/env python3
"""CFn リソース参照から、指定プロパティの Required と説明の冒頭だけを抜く（docs/69・Skill 手順3）。

    python3 tools/emu/cfn_doc.py AWS::EC2::Instance ImageId LaunchTemplate

⚠️ トークン節約のための道具——リソース参照のページを丸ごと読まない。
ページは公開ドキュメント（docs.aws.amazon.com）で、.sandbox/emu-docs/ に置いて使い回す。
出力の URL と取得日を、そのまま triage.tsv の evidence・checked に書ける。
"""
from __future__ import annotations

import datetime as dt
import html
import re
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / ".sandbox" / "emu-docs"  # ⚠️ .sandbox/emu/ の下に置かない（実行の置き場と混ざる）
BASE = "https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/"


def page_url(cfn_type: str) -> str:
    _, service, resource = cfn_type.split("::")
    return f"{BASE}aws-resource-{service.lower()}-{resource.lower()}.html"


def fetch(url: str) -> str:
    CACHE.mkdir(parents=True, exist_ok=True)
    f = CACHE / url.rsplit("/", 1)[1]
    if not f.exists():
        req = urllib.request.Request(url, headers={"User-Agent": "cfn-doc-reader"})
        with urllib.request.urlopen(req, timeout=30) as r:
            f.write_bytes(r.read())
    return f.read_text(encoding="utf-8", errors="replace")


def text(fragment: str) -> str:
    return re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", fragment))).strip()


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    cfn_type, props = sys.argv[1], sys.argv[2:]
    url = page_url(cfn_type)
    page = fetch(url)
    print(f"{url}（{dt.date.today()}）")
    for prop in props:
        # 各プロパティは <dt id="cfn-…-<小文字の名前>"> で始まり、次の <dt で終わる
        m = re.search(rf'<dt[^>]*id="cfn-[a-z0-9-]*-{re.escape(prop.lower())}"[^>]*>(.*?)(?=<dt|</dl>)', page, re.S)
        if not m:
            print(f"- {prop}: ページに見当たらない")
            continue
        body = text(m.group(1))
        req = re.search(r"Required\s*:\s*(\w+)", body)
        desc = body.split("Required")[0]
        desc = desc[len(prop):].strip() if desc.startswith(prop) else desc
        print(f"- {prop}: Required={req.group(1) if req else '?'} — {desc[:400]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
