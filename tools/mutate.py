#!/usr/bin/env python3
"""変異テストの実行器。**このリポジトリの標準の道具**。

入口の約束（docs/42 §8.2）:
- 入力:   変異の定義（対象ファイル・置換）と、確かめたい `cargo test` の呼び方
- 出力:   標準出力に「落ちた変異／生き残った変異」
- 副作用: ⚠️ **作業ツリーのソースを書き換える**。⚠️ **元は一時ディレクトリへ退避し、
          終わったら戻す**が、⚠️ **戻せないときは終了コード3で止まる（人が要る）**。
          退避先の目印は `$TMPDIR/cloud-universe-mutate-*.json`
- check:  無い（これ自体がテストを確かめる道具）。
          終了コード 0=全滅（良い） / 1=生き残りあり / 2=使い方 / 3=復元できない

変異テスト（わざとコードを壊してテストが落ちるか見る）は、このプロジェクトで
繰り返し使っている——「テストが正しい理由で通っているか」を確かめる唯一の方法で、
実際に何度も**穴を見つけている**。

# なぜ専用の実行器が要るか（2026-07-31）

その場限りのスクリプトで回していたら、**マシンが2回落ちた**。原因は2つ:

1. **変異が無限ループを作りうる**。`Vec` が伸び続けてメモリを食い尽くす
2. **`subprocess.run(timeout=)` は孫プロセスを殺さない**。`cargo` は死ぬが
   **テストバイナリは生き残って走り続ける**（実測で確認）

結果、暴走したテストバイナリがメモリを食い、**実行器のほうが OOM で殺され**、
`finally` が走らないので**ソースが変異したまま残る**。次の実行が意味不明に失敗する。

そこで:

- **プロセスグループごと殺す**（`start_new_session` + `killpg`）
- **RSSの見張り**——グループ合計が上限を超えたら待たずに殺す
- **原本は実行ごとの退避ディレクトリ**へ。正常終了で**退避もマーカーも消す**ので、
  **マーカーが残っていること自体が「前回は殺された」の証拠**になる。
  固定の場所を使い回すと、**通常終了のあとに編集した分を次回が古い原本で
  上書きする**（実ファイルを失う）
- **ハングは検出**として扱う。止まらないのも欠陥

# 復元の原則（2026-07-31レビュー指摘）

この実行器は**人のソースを書き換える**道具なので、復元だけは疑い深くする:

1. **部分復旧は成功ではない**。退避が1つでも欠けていたら、対応するソースは
   **変異したまま**かもしれない。「復元済み」として先へ進むと、変異の残った木で
   テストを回すか、そのままコミットする。だから欠けたら**マーカーを残して停止**し、
   **変異もテストも一切始めない**
2. **中身の分からない退避で上書きしない**。退避のSHA-256をマーカーに記録し、
   書き戻す前に照合する
3. **札はリポジトリごと**。`tempfile.gettempdir()` はこの機械の全クローンで共通なので、
   固定名だと**別の作業コピーの原本でこちらのソースを上書きしかねない**。
   マーカー名に絶対パスのハッシュを混ぜ、中身にも絶対パスを書いて**二重に照合**する

使い方:
    python3 tools/mutate.py plan.json
    python3 tools/mutate.py --restore-only             # 落ちた後の後始末（プラン不要）

終了コード: 0=全滅（良い） / 1=生き残りあり / 2=使い方 / 3=**復元できない（人が要る）**
          / 4=⚠️ **走らせたプロセスを止められない**（ソースは戻っているが、生き残りが
            `target-mutate` を触り続ける。**手で止めてから回し直す**）

plan.json:
    {
      "suite": {"package": "iac_core", "test": "cfn"},   // または {"package": "game_app", "lib": "play::rendering::traffic"}
      "timeout_sec": 120,
      "max_rss_mb": 3000,
      // ⚠️ **ビルドとテストで待ち時間を分ける**（2026-08-26）——
      //    `build_timeout_sec` は冷えた `target-mutate` のために延ばしてよいが、
      //    ⚠️ **`test_timeout_sec` は延ばさない**（**無限ループをその分だけ走らせる**）
      "build_timeout_sec": 2400,
      "test_timeout_sec": 120,
      "mutations": [
        {"name": "説明", "file": "crates/…/x.rs", "before": "…", "after": "…",
         "regenerate_ledger": false}
      ]
    }"""

from __future__ import annotations

import hashlib
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import typing
import tempfile
import threading
import time

REPO = pathlib.Path(__file__).resolve().parent.parent


def marker_path(repo: pathlib.Path) -> pathlib.Path:
    """マーカーの置き場。**リポジトリ外**に置く——中だと `cargo` が拾ったり、
    掃除のときに一緒に消したりする。

    名前に**絶対パスのハッシュを混ぜる**（2026-07-31レビュー指摘）。
    `tempfile.gettempdir()` は**この機械の全クローンで共通**なので、
    固定名にすると別の作業コピーと同じ札を奪い合い、
    **よそのコピーの原本でこちらのソースを上書きしかねない**。
    """
    tag = hashlib.sha256(str(repo).encode("utf-8")).hexdigest()[:12]
    return pathlib.Path(tempfile.gettempdir()) / f"cloud-universe-mutate-{tag}.json"


# マーカーは「いま変異を当てている最中」の印。正常終了で消すので、
# 残っていること自体が「前回は殺された」の証拠になる。
MARKER = marker_path(REPO)


class RestoreFailed(Exception):
    """復元しきれなかった。**部分復旧は成功ではない**（2026-07-31レビュー指摘）。

    これを投げたら**マーカーを残したまま非ゼロで止まる**。
    「戻せたぶんだけ戻して先へ進む」は、変異の残った木でテストを回すか、
    そのままコミットすることを意味する——復元の目的から見て失敗でしかない。
    """

    def __init__(self, problems: list[str], restored: list[str]) -> None:
        super().__init__("; ".join(problems))
        self.problems = problems
        self.restored = restored


def snap_name(rel: str) -> str:
    """退避側のファイル名。ディレクトリを作らず**平らに置く**。"""
    return rel.replace("/", "__")


# 退避1件ぶんの記録。古い形（素の SHA-256 文字列）も読める——
# 殺された前回のマーカーが残っていることがある（`recover_previous_run`）。
Entry = typing.Union[str, dict]


def want_sha(entry: Entry) -> str:
    """記録から SHA-256 を取り出す。"""
    return entry if isinstance(entry, str) else entry["sha256"]


def want_mtime(entry: Entry) -> typing.Optional[int]:
    """記録から更新時刻（ns）を取り出す。⚠️ **古い形には無い**ので `None`。"""
    if isinstance(entry, str):
        return None
    v = entry.get("mtime_ns")
    return v if isinstance(v, int) else None


def digest(path: pathlib.Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Snapshot:
    """1回の実行ぶんの退避。

    **固定の場所に置いて使い回さない**（2026-07-31レビュー指摘）。
    使い回すと、**通常終了のあとにソースを編集した分を、次回の起動が
    古い原本で上書きする**——実ファイルを失う。

    そこで**実行ごとに新しいディレクトリ**を作り、
    正常終了で**退避もマーカーも消す**。異常終了（SIGKILL等）のときだけ
    マーカーが残り、次回の起動がそれを見て復元する。
    """

    def __init__(self, files: list[str]) -> None:
        self.files = list(files)
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="cloud-universe-mutate-"))
        self.digests: dict[str, Entry] = {}
        for rel in self.files:
            src = REPO / rel
            dst = self.dir / snap_name(rel)
            want = digest(src)
            # 原本の更新時刻も控える。内容を戻しても mtime が進むと Cargo は再ビルドする
            # （2026-08-26 実測で `game_app` に 28分が乗った）。
            mtime_ns = src.stat().st_mtime_ns
            shutil.copy(src, dst)
            # 退避できたことを確かめてから記録する（記録した鍵で開かない金庫を作らない）
            if digest(dst) != want:
                raise RestoreFailed([f"{rel}: 退避のコピーが原本と違う ({dst})"], [])
            self.digests[rel] = {"sha256": want, "mtime_ns": mtime_ns}
        MARKER.write_text(
            json.dumps(
                {"repo": str(REPO), "dir": str(self.dir), "files": self.digests},
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )

    def original(self, rel: str) -> str:
        """退避してある原本。**照合してから返す**——壊れた退避を元に
        変異を作ると、変異ではなく**破壊**をソースへ書き込む。"""
        src = self.dir / snap_name(rel)
        if not src.exists():
            raise RestoreFailed([f"{rel}: 実行中に退避が消えた ({src})"], [])
        if digest(src) != want_sha(self.digests[rel]):
            raise RestoreFailed([f"{rel}: 実行中に退避が壊れた ({src})"], [])
        return src.read_text(encoding="utf-8")

    def restore(self) -> list[str]:
        """原本へ戻す。**戻したファイルの一覧**を返す。"""
        return restore_from(self.dir, self.digests)

    def release(self) -> None:
        """正常終了。**退避とマーカーを消す**——次回に持ち越さない。"""
        MARKER.unlink(missing_ok=True)
        shutil.rmtree(self.dir, ignore_errors=True)


def restore_from(snap_dir: pathlib.Path, entries: dict[str, Entry]) -> list[str]:
    """退避から原本へ戻す。`entries` は `{相対パス: {sha256, mtime_ns}}`。

    **確かめられたものだけ書く**。欠け・不一致が1つでもあれば、
    戻せたぶんを戻したうえで [`RestoreFailed`] を投げる——
    呼び側はそこで**止まる**義務がある。

    ⚠️ **更新時刻も原本へ戻す**（2026-08-26）——**内容を戻しても mtime が進むと
    Cargo は再ビルドする**（実測で `game_app` の28分が乗った）。

    ⚠️ **戻すのは「書いた中身が原本と同じ」と確かめた後だけ**である
    ——**内容が違うまま mtime を古くすると、Cargo は壊れたソースを
    新鮮だと信じる**。⚠️ **これは再ビルドより遥かに悪い。**
    """
    changed: list[str] = []
    problems: list[str] = []
    for rel, entry in sorted(entries.items()):
        want = want_sha(entry)
        src = snap_dir / snap_name(rel)
        if not src.exists():
            problems.append(f"{rel}: 退避が無い（{src}）")
            continue
        got = digest(src)
        if got != want:
            problems.append(
                f"{rel}: 退避が壊れている（{src}） sha256={got[:12]}… ≠ 記録 {want[:12]}…"
            )
            continue
        target = REPO / rel
        if not target.exists() or target.read_bytes() != src.read_bytes():
            changed.append(rel)
        shutil.copy(src, target)
        # 書いた結果を読み直して照合する——ここを信用で飛ばさない
        if digest(target) != want:
            problems.append(f"{rel}: 書き戻しに失敗した（{target}）")
            continue
        mtime_ns = want_mtime(entry)
        if mtime_ns is not None:
            os.utime(target, ns=(mtime_ns, mtime_ns))
    if problems:
        raise RestoreFailed(problems, changed)
    return changed


def recover_previous_run() -> list[str]:
    """**前回が殺されていたら**復元する。マーカーが残っているときだけ動く。

    読めない札・よその札は**消さずに投げる**。木がどうなっているか分からないのに
    「無かったこと」にするのが一番危ない。
    """
    if not MARKER.exists():
        return []
    try:
        state = json.loads(MARKER.read_text(encoding="utf-8"))
        repo = state["repo"]
        snap_dir = pathlib.Path(state["dir"])
        entries = state["files"]
        # 新旧どちらの形も受ける——殺された前回のマーカーは古い形（素の sha256）で残っている。
        # 読めない札を「無かったこと」にしない
        if not isinstance(entries, dict) or not all(
            isinstance(k, str)
            and (
                isinstance(v, str)
                or (isinstance(v, dict) and isinstance(v.get("sha256"), str))
            )
            for k, v in entries.items()
        ):
            raise ValueError("files が {相対パス: sha256 または {sha256, mtime_ns}} ではない")
    except (OSError, ValueError, KeyError, TypeError) as e:
        raise RestoreFailed([f"マーカーを読めない（{MARKER}）: {e}"], []) from e
    if repo != str(REPO):
        # 別の作業コピーの札。ここで復元するとよそのソースでこちらを上書きする。
        # 名前にパスのハッシュを混ぜてあるので普通は起きないが、リポジトリを移動したときなどに起こりうる
        raise RestoreFailed(
            [f"別の作業コピーのマーカー: 記録={repo} / いま={REPO}"], []
        )
    changed = restore_from(snap_dir, entries)
    shutil.rmtree(snap_dir, ignore_errors=True)
    MARKER.unlink(missing_ok=True)
    return changed


def group_rss_mb(pgid: int) -> float:
    """プロセスグループ全体の RSS 合計（MB）。"""
    try:
        out = subprocess.run(
            ["ps", "-Ao", "pgid=,rss="], capture_output=True, text=True, timeout=10
        ).stdout
    except (OSError, subprocess.SubprocessError):
        return 0.0
    total = 0
    for line in out.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[0].isdigit() and parts[1].isdigit():
            if int(parts[0]) == pgid:
                total += int(parts[1])
    return total / 1024


class CannotStop(RuntimeError):
    """⚠️ **走らせたプロセスを止められなかった**（2026-08-26レビュー指摘・P1）。

    ⚠️ **生き残りが `target-mutate` を触り続ける**ので、⚠️ **次の変異へ進んではいけない。**
    ✅ **ソースの復元は `finally` で必ず行い、そのうえで非ゼロで終わる。**
    """


def kill_group(pgid: int) -> bool:
    """**グループごと**殺す。`cargo` だけ殺してもテストバイナリは走り続ける。

    ⚠️ **殺せたかを返す**（2026-08-26レビュー指摘・P1）——
    ⚠️ **殺せないのに成功として進むと、生き残った `cargo`/テストが `target-mutate`
    を触り続けたまま、復元も次の変異も進む**。
    ⚠️ **「復元は必ず行う」と「停止失敗を成功扱いしない」は両立する**
    ——**復元は `finally` で行い、停止の失敗は返り値で伝えて呼び手が止まる。**
    """
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(pgid, sig)
        except ProcessLookupError:
            # もう居ない＝止まっている
            return True
        except PermissionError:
            # 殺す権限が無い（グループが別のセッションへ移った等）——例外は投げない
            # （復元まで巻き込む）が、成功にもしない。
            return False
        time.sleep(0.3)
    # SIGKILL まで送って例外が出なかった——生死は確かめられないが、送りきった
    return True


def suite_args(suite: dict) -> tuple[list[str], list[str]]:
    """`suite` から cargo の引数と、テストバイナリへ渡す絞り込みを作る。

    **`--test`（結合テスト）と `--lib`（本体に同居するテスト）の両方**を扱う。
    片方しか無いと、`#[cfg(test)] mod tests` に書いたテストへ変異を当てられない。

        {"package": "iac_core", "test": "cfn"}        → cargo test -p iac_core --test cfn
        {"package": "game_app", "lib": "play::rendering::traffic"}  → cargo test -p game_app --lib play::rendering::traffic

    `lib` の値は絞り込み文字列（空文字ならlib全体）。

    ⚠️ **`test` にも絞り込みを書ける**（docs/42 段1）——`game_app` の結合テストは
    用途別の5本へ畳んだので、`--test play_ui` だけだと**218件を毎回走らせる**ことになる。
    ⚠️ **変異1つあたりの実行時間が伸びると、変異テストそのものをやらなくなる。**

        {"package": "game_app", "test": "play_ui", "filter": "inline_edit::"}
            → cargo test -p game_app --test play_ui inline_edit::

    絞り込みは**モジュール名＝元のファイル名**で効く（`#[path]` で束ねているため）。
    """
    if "test" in suite and "lib" in suite:
        raise SystemExit("suite に test と lib の両方は書けない")
    if "lib" in suite:
        if "filter" in suite:
            raise SystemExit("lib の絞り込みは lib の値そのものに書く")
        f = suite["lib"]
        return ["--lib"], ([f] if f else [])
    f = suite.get("filter", "")
    return ["--test", suite["test"]], ([f] if f else [])


def mutation_env() -> dict:
    """⚠️ **変異のビルドは別の `target/` でやる**（2026-08-26レビュー指摘・P1）。

    ⚠️ **これは「速さ」ではなく「汚染」の話である**——
    **変異版を通常の `target/` でビルドし、そのあとソースの内容と mtime を戻すと、
    成果物のほうがソースより新しくなる**。⚠️ **Cargo はそれを fresh と見なし、
    変異版の `rlib` を「正常版」として使い続ける**。

    ⚠️ **内容と mtime しか見ない検査では、この汚染は捕まらない**
    ——**壊れているのはソースではなく `target/` の側**だから。

    ✅ **別の `CARGO_TARGET_DIR` に閉じ込めれば、通常の成果物には一切触れない。**
    ⚠️ **代償はビルド時間**（変異のたびに冷えた木を組む）だが、
    ⚠️ **「検証済み」と信じたバイナリが変異版である**ほうが遥かに悪い。
    """
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(REPO / "target-mutate")
    return env


def build_suite(suite: dict, timeout_sec: int) -> bool:
    """**先にビルドだけ済ませる**。

    ビルドと実行を分けないと、**見張りがビルドのメモリを見てしまう**——
    実測で `ledger.rs` を触った再ビルドが 2.0 GB に達し、
    上限 2.5 GB との差が小さくて**誤検出**が出た（2026-07-31）。
    分けておけば、上限は「テストバイナリとして異常か」だけを意味する。
    """
    proc = subprocess.Popen(
        ["cargo", "test", "-p", suite["package"], *suite_args(suite)[0], "--no-run"],
        cwd=REPO,
        # 変異のビルドは通常の `target/` を汚さない（上の但し書き）
        env=mutation_env(),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        return proc.wait(timeout=timeout_sec) == 0
    except subprocess.TimeoutExpired:
        if not kill_group(os.getpgid(proc.pid)):
            # 止められなかった——生き残りが `target-mutate` を触り続けるので次の変異へ進めない。
            # 専用の結果を返して呼び手を止める
            raise CannotStop(f"ビルドを止められない（pgid={os.getpgid(proc.pid)}）") from None
        return False


def run_suite(suite: dict, build_timeout_sec: int, test_timeout_sec: int, max_rss_mb: int) -> str:
    """テストを1回走らせて、結果を短い文字列で返す。

    ⚠️ **ビルドとテストで待ち時間を分ける**（2026-08-26レビュー指摘）——
    ⚠️ **同じ値を使うと、無限ループの変異をビルド待ちと同じだけ走らせる**
    （**`target-mutate` が冷えているとビルドに数十分かかる**ので、その値をテストへ流用すると
    **無限ループを数十分走らせる**ことになる）。
    """
    # ビルドは見張りの外（上の理由）。ビルドが通らない変異は COMPILE-ERR
    if not build_suite(suite, build_timeout_sec):
        return "COMPILE-ERR"
    cargo_args, filters = suite_args(suite)
    proc = subprocess.Popen(
        ["cargo", "test", "-p", suite["package"], *cargo_args, *filters],
        cwd=REPO,
        # 変異のビルドは通常の `target/` を汚さない（`mutation_env` の但し書き）
        env=mutation_env(),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        # 新しいセッション＝新しいプロセスグループ。子孫がまとめて入る
        start_new_session=True,
    )
    pgid = os.getpgid(proc.pid)
    verdict: list[str] = []

    peak = [0.0]

    def watchdog() -> None:
        while proc.poll() is None:
            rss = group_rss_mb(pgid)
            peak[0] = max(peak[0], rss)
            if rss > max_rss_mb:
                verdict.append(f"メモリ超過({rss:.0f}MB) OK")
                # 別スレッドなので例外を投げられない——止められなかったことを結果に残す
                if not kill_group(pgid):
                    verdict.clear()
                    verdict.append("⚠ 止められない（生き残りが target-mutate を触る）")
                return
            time.sleep(0.3)

    guard = threading.Thread(target=watchdog, daemon=True)
    guard.start()

    try:
        out, _ = proc.communicate(timeout=test_timeout_sec)
    except subprocess.TimeoutExpired:
        if not kill_group(pgid):
            raise CannotStop(f"テストを止められない（pgid={pgid}）") from None
        try:
            proc.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            pass
        # 止まらないのも欠陥——検出として数える
        return "止まらない OK"

    if verdict:
        return verdict[0]

    m = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", out or "")
    if not m:
        return "COMPILE-ERR"
    if int(m.group(2)) > 0:
        return "落ちた OK"
    # 生き残ったときはピークも出す——上限に近ければ、次の「メモリ超過」が
    # 本物か誤検出かを判断できる
    return f"★通ってしまう(peak {peak[0]:.0f}MB)"


def regenerate_ledger(timeout_sec: int) -> bool:
    """台帳から生成物を作り直す。**ここも孫プロセス対策の中**（2026-07-31レビュー指摘）。

    `property_defs.py` は `rustfmt` を呼ぶ。素の `subprocess.run(timeout=)` だと
    **親だけ死んで孫が残る**——今回塞いだはずの問題が再発する。
    """
    proc = subprocess.Popen(
        [
            sys.executable,
            "tools/property_defs.py",
            "assets/property-ledger.tsv",
            "crates/iac_core/src/ledger_generated.rs",
        ],
        cwd=REPO,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        return proc.wait(timeout=timeout_sec) == 0
    except subprocess.TimeoutExpired:
        if not kill_group(os.getpgid(proc.pid)):
            raise CannotStop(f"止められない（pgid={os.getpgid(proc.pid)}）") from None
        return False


def report_restore_failure(e: RestoreFailed) -> int:
    """復元できなかったときの報告。**ここから先へは進ませない**。"""
    print("‼ 復元できなかった。変異もテストも始めない", file=sys.stderr)
    for p in e.problems:
        print(f"  - {p}", file=sys.stderr)
    if e.restored:
        print(f"  戻せたぶん: {', '.join(e.restored)}", file=sys.stderr)
    print(f"  マーカーは残す: {MARKER}", file=sys.stderr)
    print(
        "  ソースが変異したまま残っている可能性がある。"
        "`jj diff` で確かめ、手で戻してからマーカーを消すこと。",
        file=sys.stderr,
    )
    return 3


def main() -> int:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]

    # 前回が殺されていたら、まずここで直す。マーカーが残っているときだけ動くので、
    # 通常終了のあとに編集したソースを踏み潰すことはない。
    # プランより先にやる——後始末はプランが無くても（壊れていても）できる必要がある
    try:
        recovered = recover_previous_run()
    except RestoreFailed as e:
        return report_restore_failure(e)
    if recovered:
        print(f"⚠ 前回の実行が異常終了していたので復元した: {', '.join(recovered)}\n")

    if "--restore-only" in sys.argv:
        if not recovered:
            # どこを見て「無い」と言ったかを出す。`tempfile.gettempdir()` は
            # macOS では `/tmp` ではないので、出さないと確かめようがない
            print(f"復元: （前回の変異は残っていない）\n  マーカー: {MARKER}")
        return 0

    if len(args) != 1:
        print(__doc__)
        return 2

    plan = json.loads(pathlib.Path(args[0]).read_text(encoding="utf-8"))
    muts = plan["mutations"]
    files = sorted({m["file"] for m in muts})
    # 台帳を作り直す変異があるなら、生成物も原本として退避しておく
    if any(m.get("regenerate_ledger") for m in muts):
        files = sorted(set(files) | {"crates/iac_core/src/ledger_generated.rs"})

    suite = plan["suite"]
    # ビルドとテストで時間の上限を分ける。`timeout_sec` は互換のため残す（両方の既定になる）
    timeout_sec = plan.get("timeout_sec", 120)
    build_timeout_sec = plan.get("build_timeout_sec", timeout_sec)
    # テスト側は既定のまま——ビルドを延ばしても無限ループの見張りは延ばさない
    test_timeout_sec = plan.get("test_timeout_sec", 120)
    # ビルドは見張りの外なので、これはテストバイナリとして異常かの線。
    # 普通のテストは数十MBで済むため、既定は十分に余裕がある
    max_rss_mb = plan.get("max_rss_mb", 1000)

    snapshot = Snapshot(files)
    survivors = []
    failure: RestoreFailed | None = None
    # 止められなかったときは、復元してから非ゼロで終わる
    cannot_stop: CannotStop | None = None
    try:
        for m in muts:
            rel, before, after = m["file"], m["before"], m["after"]
            original = snapshot.original(rel)
            hits = original.count(before)
            if hits != 1:
                print(f"{'パターン不一致':16} {m['name']}  (出現={hits})")
                survivors.append(f"{m['name']} [パターン不一致]")
                continue

            snapshot.restore()
            (REPO / rel).write_text(original.replace(before, after, 1), encoding="utf-8")
            if m.get("regenerate_ledger") and not regenerate_ledger(timeout_sec):
                # 生成に失敗したまま走らせない——何を測っているか分からなくなる
                print(f"{'生成が失敗':16} {m['name']}")
                survivors.append(f"{m['name']} [生成が失敗]")
                continue

            v = run_suite(suite, build_timeout_sec, test_timeout_sec, max_rss_mb)
            if "OK" not in v:
                survivors.append(m["name"])
            print(f"{v:16} {m['name']}")
            sys.stdout.flush()
    except RestoreFailed as e:
        failure = e
    except CannotStop as e:
        # 止められなかった——次の変異へ進まない。生き残りが `target-mutate` を触り続けるので、
        # 「通った／落ちた」のどちらとして数えても嘘になる。復元は下の `finally` が必ず行い、
        # そのうえで非ゼロで終わる。
        cannot_stop = e
    finally:
        try:
            snapshot.restore()
        except RestoreFailed as e:
            failure = e
        else:
            # 戻し終えたときだけ退避を消す——次回に持ち越さない。戻せたなら木は綺麗なので、
            # 途中で何が起きていても消してよい（`restore()` が投げたらここへ来ない）
            snapshot.release()

    if failure is not None:
        return report_restore_failure(failure)
    if cannot_stop is not None:
        # ソースは戻っている（`finally`）が、プロセスは生きている
        print(f"\n⛔ {cannot_stop}", file=sys.stderr)
        print("⚠ 生き残りが target-mutate を触り続ける。手で止めてから回し直すこと。", file=sys.stderr)
        return 4

    print("\n未検出:", "なし" if not survivors else survivors)
    return 1 if survivors else 0


if __name__ == "__main__":
    sys.exit(main())
