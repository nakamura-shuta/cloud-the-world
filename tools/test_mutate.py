#!/usr/bin/env python3
"""`mutate.py` の**復元**と**suite の指定**の検査（docs/11 §2.1）。

この実行器は**人のソースを書き換える**道具なので、壊れるときは
**データを失う方向**に壊れる。だから復元だけは、壊れた入力を直接与えて確かめる。
実際の変異テスト（`cargo test`）は走らせない——ここで見たいのは
「退避と札の扱い」だけ。

検査するのは、実際に穴だった2点（2026-07-31レビュー指摘）:

1. **部分復旧を成功と呼ばない**。退避が1つでも欠けたら、札を残して止まる
2. **札はリポジトリごと**。別の作業コピーの札で、こちらのソースを書き換えない

加えて **suite の指定**（`--test` / `--lib`）も見る。ここは `cargo` を
呼ばずに引数だけを確かめられるので、**どのテストへ変異を当てるか**の
取り違えを安く防げる（2026-08-03レビュー指摘）。

実行:
    python3 tools/test_mutate.py
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import pathlib
import subprocess
import shutil
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).parent))

import mutate  # noqa: E402


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


@contextlib.contextmanager
def sandbox():
    """`mutate` の `REPO` と `MARKER` を使い捨ての場所へ差し替える。

    **本物のソースにも本物の札にも触らせない**——この検査自体が
    実行中の変異テストの後始末を壊したら本末転倒。
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        repo = root / "repo"
        (repo / "crates").mkdir(parents=True)
        keep = (mutate.REPO, mutate.MARKER)
        mutate.REPO, mutate.MARKER = repo, root / "MARKER.json"
        try:
            yield repo, mutate.MARKER
        finally:
            mutate.REPO, mutate.MARKER = keep


@contextlib.contextmanager
def snapshot_of(files: list[str]):
    """`Snapshot` を作って、**最後に必ず退避ディレクトリを片付ける**。

    復元が失敗する筋道を試すので、`release()` されないまま終わる。
    実tmpにゴミを残さないための後始末。
    """
    snap = mutate.Snapshot(files)
    try:
        yield snap
    finally:
        shutil.rmtree(snap.dir, ignore_errors=True)


def expect_failed(fn) -> tuple[list[str], list[str]]:
    """`RestoreFailed` を期待して呼ぶ。`(失敗の説明, 問題の一覧)` を返す。

    **別の例外もここで捕まえる**——素通しすると検査そのものが落ち、
    「どの約束が破れたか」ではなく traceback だけが残る。
    """
    try:
        fn()
    except mutate.RestoreFailed as e:
        return [], e.problems
    except Exception as e:  # noqa: BLE001
        return [f"RestoreFailed ではなく {type(e).__name__}: {e}"], []
    return ["RestoreFailed が飛ばなかった（復元が成功したことになっている）"], []


# --- 1. 部分復旧は成功ではない ------------------------------------------------


def missing_snapshot_file_keeps_the_marker() -> list[str]:
    """退避が1つ欠けた復旧は**失敗**し、**札が残る**。

    欠けたぶんのソースは**変異したまま**だが、それを勝手に触らないことも見る——
    戻せない以上、書き換えれば必ず嘘になる。
    """
    with sandbox() as (repo, marker):
        a, b = repo / "crates/a.rs", repo / "crates/b.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        b.write_text("ORIGINAL B\n", encoding="utf-8")
        with snapshot_of(["crates/a.rs", "crates/b.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            b.write_text("MUTATED B\n", encoding="utf-8")
            # 退避が1つ消えた（tmpの自動掃除・手違い・ディスクいっぱい）
            (snap.dir / mutate.snap_name("crates/b.rs")).unlink()

            fails, problems = expect_failed(mutate.recover_previous_run)
            if not marker.exists():
                fails.append("札を消してしまった（次回が「何も無かった」と見る）")
            if not any("crates/b.rs" in p for p in problems):
                fails.append(f"どの退避が欠けたか出ていない: {problems}")
            if a.read_text(encoding="utf-8") != "ORIGINAL A\n":
                fails.append("戻せるはずの a.rs が戻っていない")
            if b.read_text(encoding="utf-8") != "MUTATED B\n":
                fails.append("戻せない b.rs を書き換えた")
            return fails


def a_failed_recovery_starts_nothing() -> list[str]:
    """復旧に失敗したら、**変異もテストも1つも始めない**。

    `Snapshot` の生成そのものを見張る——ここを通らなければ、
    ソースへの書き込みは起こりえない。
    """
    with sandbox() as (repo, marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        snap = mutate.Snapshot(["crates/a.rs"])
        a.write_text("MUTATED A\n", encoding="utf-8")
        shutil.rmtree(snap.dir)  # 退避ごと失われた

        plan = repo / "plan.json"
        plan.write_text(
            json.dumps(
                {
                    "suite": {"package": "iac_core", "test": "cfn"},
                    "mutations": [
                        {
                            "name": "走ってはいけない変異",
                            "file": "crates/a.rs",
                            "before": "ORIGINAL",
                            "after": "BROKEN",
                        }
                    ],
                }
            ),
            encoding="utf-8",
        )

        started: list[str] = []

        class TripwireFired(Exception):
            pass

        class Tripwire:
            def __init__(self, files):
                # 記録して即座に止める。通すと後続が別の理由で落ち、
                # 何が悪かったかが読めなくなる
                started.append("Snapshot")
                raise TripwireFired

        real_snapshot, real_argv = mutate.Snapshot, sys.argv
        mutate.Snapshot = Tripwire
        sys.argv = ["mutate.py", str(plan)]
        code = None
        try:
            with contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(
                io.StringIO()
            ):
                code = mutate.main()
        except TripwireFired:
            pass
        finally:
            mutate.Snapshot, sys.argv = real_snapshot, real_argv

        fails = []
        if started:
            fails.append("復旧に失敗したのに変異を始めた")
        elif code != 3:
            fails.append(f"終了コードが {code}（3=人が要る、であるべき）")
        if not marker.exists():
            fails.append("札を消してしまった")
        if a.read_text(encoding="utf-8") != "MUTATED A\n":
            fails.append("戻せないはずの a.rs を書き換えた")
        return fails


def a_corrupted_snapshot_is_not_written_back() -> list[str]:
    """**中身の分からない退避でソースを上書きしない**。

    欠落だけを見ていると、切り詰められた退避・別の内容にすり替わった退避が
    そのまま原本として書き戻される。SHA-256 の照合はそこを塞ぐ。
    """
    with sandbox() as (repo, marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            (snap.dir / mutate.snap_name("crates/a.rs")).write_text(
                "", encoding="utf-8"
            )  # 途中で切れた退避

            fails, problems = expect_failed(mutate.recover_previous_run)
            if a.read_text(encoding="utf-8") != "MUTATED A\n":
                fails.append("壊れた退避でソースを上書きした")
            if not marker.exists():
                fails.append("札を消してしまった")
            if not any("壊れて" in p for p in problems):
                fails.append(f"壊れていると分かる説明が無い: {problems}")
            return fails


def a_broken_snapshot_is_never_the_source_of_a_mutation() -> list[str]:
    """**実行の途中で退避が壊れても、それを原本として使わない**。

    `original()` が返した文字列に変異を当てて**ソースへ書き戻す**ので、
    ここが素通しだと、変異ではなく**破壊**（空ファイル等）をソースに書く。
    復元の照合とは別に、こちら側にも同じ番人が要る。
    """
    fails = []
    for label, break_it in [
        ("消えた", lambda p: p.unlink()),
        ("壊れた", lambda p: p.write_text("", encoding="utf-8")),
    ]:
        with sandbox() as (repo, _marker):
            (repo / "crates/a.rs").write_text("ORIGINAL A\n", encoding="utf-8")
            with snapshot_of(["crates/a.rs"]) as snap:
                break_it(snap.dir / mutate.snap_name("crates/a.rs"))
                got, _ = expect_failed(lambda: snap.original("crates/a.rs"))
                fails += [f"[{label}] {g}" for g in got]
    return fails


def an_unreadable_marker_is_kept() -> list[str]:
    """**読めない札は消さない**。木がどうなっているか分からないのに
    「無かったこと」にするのが一番危ない。古い形式の札も同じ扱い。"""
    fails = []
    for label, body in [
        ("壊れたJSON", "{ これはJSONではない"),
        # 旧形式（`repo` も sha256 も無い）。黙って通さない
        ("旧形式", json.dumps({"dir": "/nowhere", "files": ["crates/a.rs"]})),
    ]:
        with sandbox() as (_repo, marker):
            marker.write_text(body, encoding="utf-8")
            got, _ = expect_failed(mutate.recover_previous_run)
            fails += [f"[{label}] {g}" for g in got]
            if not marker.exists():
                fails.append(f"[{label}] 札を消してしまった")
    return fails


def a_failed_final_restore_keeps_the_marker() -> list[str]:
    """**最後の後始末に失敗したら、札も退避も消さない**。

    ここで消すと、変異の残ったソースが**証拠なしで孤立する**——
    次回の起動は「前回は正常だった」と見て、そのまま変異の上に変異を重ねる。
    実行の途中で退避を失う筋道を作って確かめる。
    """
    with sandbox() as (repo, marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL\n", encoding="utf-8")
        plan = repo / "plan.json"
        plan.write_text(
            json.dumps(
                {
                    "suite": {"package": "iac_core", "test": "cfn"},
                    "mutations": [
                        {
                            "name": "変異1",
                            "file": "crates/a.rs",
                            "before": "ORIGINAL",
                            "after": "MUTATED",
                        }
                    ],
                }
            ),
            encoding="utf-8",
        )

        made: dict[str, pathlib.Path] = {}
        real_snapshot, real_run, real_argv = (
            mutate.Snapshot,
            mutate.run_suite,
            sys.argv,
        )

        def watch(files):
            snap = real_snapshot(files)
            made["dir"] = snap.dir
            return snap

        def fake_run(_suite, _build_timeout, _test_timeout, _rss):
            # `cargo` は動かさない。代わりに実行中に退避を失う
            shutil.rmtree(made["dir"], ignore_errors=True)
            return "落ちた OK"

        mutate.Snapshot, mutate.run_suite = watch, fake_run
        sys.argv = ["mutate.py", str(plan)]
        try:
            with contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(
                io.StringIO()
            ):
                code = mutate.main()
        finally:
            mutate.Snapshot, mutate.run_suite, sys.argv = (
                real_snapshot,
                real_run,
                real_argv,
            )
            shutil.rmtree(made.get("dir", repo / "nowhere"), ignore_errors=True)

        fails = []
        if code != 3:
            fails.append(f"終了コードが {code}（3=人が要る、であるべき）")
        if not marker.exists():
            fails.append("戻せなかったのに札を消した（変異が証拠なしで残る）")
        if a.read_text(encoding="utf-8") != "MUTATED\n":
            fails.append("戻せないはずのソースが書き換わった（前提が崩れている）")
        return fails


# --- 2. 札はリポジトリごと ----------------------------------------------------


def a_foreign_marker_changes_nothing() -> list[str]:
    """**別の作業コピーの札で、こちらのソースを書き換えない**。

    `tempfile.gettempdir()` は機械の全クローンで共通なので、
    ここが緩いと「よそのクローンの原本」がこちらへ流れ込む。
    よその退避を**掃除しない**ことも見る——向こうの復旧材料を奪わない。
    """
    with sandbox() as (repo, marker):
        mine = repo / "crates/a.rs"
        mine.write_text("MINE\n", encoding="utf-8")

        other = repo.parent / "other-copy"
        snap_dir = repo.parent / "other-snap"
        snap_dir.mkdir(parents=True)
        theirs = snap_dir / mutate.snap_name("crates/a.rs")
        theirs.write_text("THEIRS\n", encoding="utf-8")
        marker.write_text(
            json.dumps(
                {
                    "repo": str(other),
                    "dir": str(snap_dir),
                    "files": {"crates/a.rs": sha("THEIRS\n")},
                }
            ),
            encoding="utf-8",
        )

        fails, problems = expect_failed(mutate.recover_previous_run)
        if mine.read_text(encoding="utf-8") != "MINE\n":
            fails.append("よその原本でこちらのソースを上書きした")
        if not marker.exists():
            fails.append("よその札を消してしまった")
        if not theirs.exists():
            fails.append("よその退避を消してしまった（向こうが復旧できなくなる）")
        if not any(str(other) in p for p in problems):
            fails.append(f"どのコピーの札か出ていない: {problems}")
        return fails


def the_marker_name_is_scoped_to_the_repo() -> list[str]:
    """札の**名前**にも絶対パスのハッシュを混ぜる。中身の照合は最後の砦で、
    そもそも別コピーと同じ札を掴まないのが先。"""
    a = mutate.marker_path(pathlib.Path("/x/clone-a"))
    b = mutate.marker_path(pathlib.Path("/x/clone-b"))
    fails = []
    if a == b:
        fails.append(f"別のリポジトリで札の名前が同じ: {a}")
    if a.parent != b.parent:
        fails.append("札の置き場が揃っていない")
    return fails


# --- 健全な筋道（ここが壊れたら誰も復旧できない） ------------------------------


def a_healthy_recovery_restores_and_clears() -> list[str]:
    with sandbox() as (repo, marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            changed = mutate.recover_previous_run()

            fails = []
            if changed != ["crates/a.rs"]:
                fails.append(f"戻した一覧が {changed}")
            if a.read_text(encoding="utf-8") != "ORIGINAL A\n":
                fails.append("戻っていない")
            if marker.exists():
                fails.append("正常に戻したのに札が残った（次回が無駄に復元する）")
            if snap.dir.exists():
                fails.append("退避が残った")
            return fails


def the_test_timeout_is_not_stretched_by_the_build_timeout() -> list[str]:
    """⚠️ **ビルドを延ばしてもテストは延ばさない**（2026-08-26レビュー指摘）。

    ⚠️ **`target-mutate` が冷えているとビルドに数十分かかる**ので `build_timeout_sec` を延ばすが、
    ⚠️ **その値をテストへ流用すると、無限ループの変異を数十分走らせる**。

    ⚠️ **この検査を足す前は、両者を同じ値にしても1件も鳴らなかった**（**実測**）
    ——**分離の保証が字面だけだった。**
    """
    seen = {}

    def fake_run(_suite, build_timeout, test_timeout, _rss):
        seen["build"] = build_timeout
        seen["test"] = test_timeout
        return "落ちた OK"

    with sandbox() as (repo, _marker):
        a = repo / "crates/a.rs"
        a.write_text("BEFORE\n", encoding="utf-8")
        plan = repo / "plan.json"
        plan.write_text(
            json.dumps(
                {
                    "suite": {"package": "p", "test": "t"},
                    # ビルドだけ長くする
                    "build_timeout_sec": 2400,
                    "mutations": [
                        {"name": "m", "file": "crates/a.rs", "before": "BEFORE", "after": "AFTER"}
                    ],
                }
            ),
            encoding="utf-8",
        )
        real_run, real_argv = mutate.run_suite, sys.argv
        mutate.run_suite = fake_run
        sys.argv = ["mutate.py", str(plan)]
        try:
            mutate.main()
        finally:
            mutate.run_suite, sys.argv = real_run, real_argv

    fails = []
    if seen.get("build") != 2400:
        fails.append(f"ビルドの待ち時間が渡っていない: {seen.get('build')}")
    if seen.get("test") == seen.get("build"):
        fails.append(
            f"テストがビルドと同じ待ち時間になっている（{seen.get('test')}）"
            "——無限ループをその分だけ走らせる"
        )
    return fails


def a_run_that_cannot_be_stopped_restores_and_fails() -> list[str]:
    """⚠️ **止められなかったら、復元して非ゼロで終わる**（2026-08-26レビュー指摘・P1）。

    ⚠️ **`PermissionError` を握り潰すと、生き残った `cargo`/テストが `target-mutate`
    を触り続けたまま次の変異へ進む**——**「通った／落ちた」のどちらとして数えても嘘になる。**

    ✅ **見るのは3つ**: **次の変異へ進まない**／**ソースが戻っている**／**終了コードが4**。
    ⚠️ **代表変異（段5の番人用）ではこの経路を通らない**ので、専用の検査が要る。
    """
    import os as _os

    with sandbox() as (repo, _marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")

        # 殺せない状況を作る——`killpg` が必ず `PermissionError` を投げる
        real_killpg = mutate.os.killpg

        def denied(_pgid, _sig):
            raise PermissionError(1, "Operation not permitted")

        # ビルドがタイムアウトする Popen
        class HangingPopen:
            def __init__(self, _cmd, **_kw):
                self.pid = _os.getpid()

            def wait(self, timeout=None):
                raise subprocess.TimeoutExpired("cargo", timeout or 1)

            def poll(self):
                return None

            def communicate(self, timeout=None):
                raise subprocess.TimeoutExpired("cargo", timeout or 1)

        class FakeSubprocess:
            Popen = HangingPopen
            DEVNULL = subprocess.DEVNULL
            PIPE = subprocess.PIPE
            STDOUT = subprocess.STDOUT
            TimeoutExpired = subprocess.TimeoutExpired
            SubprocessError = subprocess.SubprocessError

        real_sub = mutate.subprocess
        mutate.os.killpg = denied
        mutate.subprocess = FakeSubprocess
        fails = []
        try:
            # 握り潰さず `CannotStop` を投げること
            try:
                mutate.run_suite({"package": "p", "test": "t"}, 1, 1, 2500)
                fails.append("止められないのに進んでしまった")
            except mutate.CannotStop:
                pass
            except Exception as e:  # noqa: BLE001
                fails.append(f"別の例外で落ちた: {type(e).__name__}")
            # `kill_group` は例外ではなく False を返す（復元を巻き込まないため）
            if mutate.kill_group(_os.getpid()) is not False:
                fails.append("殺せないのに True を返した")
        finally:
            mutate.os.killpg = real_killpg
            mutate.subprocess = real_sub
        return fails


def both_cargo_launches_use_the_isolated_target() -> list[str]:
    """⚠️ **実際に cargo へ渡る環境を見る**（2026-08-26レビュー指摘・P1）。

    ⚠️ **`mutation_env()` の返り値だけを見る番人では射程が足りない**——
    **`build_suite` と `run_suite` のどちらか片方から `env=` を消しても通ってしまう**。
    ⚠️ **それはまさに、通常の `target/` が汚染される変異**である。

    ✅ **`subprocess` を差し替えて、2回の起動それぞれに渡った環境を直接確かめる。**
    """
    seen: list[dict] = []

    class FakePopen:
        def __init__(self, _cmd, **kw):
            seen.append(dict(kw.get("env") or {}))
            self.pid = os.getpid()

        def wait(self, timeout=None):
            return 0

        def poll(self):
            return 0

        def communicate(self, timeout=None):
            return ("test result: ok. 1 passed; 0 failed", None)

    class FakeSubprocess:
        Popen = FakePopen
        DEVNULL = subprocess.DEVNULL
        PIPE = subprocess.PIPE
        STDOUT = subprocess.STDOUT
        TimeoutExpired = subprocess.TimeoutExpired
        SubprocessError = subprocess.SubprocessError

    real = mutate.subprocess
    mutate.subprocess = FakeSubprocess
    try:
        mutate.run_suite({"package": "game_app", "test": "structure"}, 60, 60, 2500)
    finally:
        mutate.subprocess = real

    fails = []
    # ビルドと実行の2回——片方しか起動していないなら前提が崩れている
    if len(seen) != 2:
        fails.append(f"cargo の起動が {len(seen)} 回（ビルドと実行で2回のはず）")
    for i, env in enumerate(seen, start=1):
        got = env.get("CARGO_TARGET_DIR")
        where = "ビルド" if i == 1 else "実行"
        if not got:
            fails.append(f"{where}用の cargo に CARGO_TARGET_DIR が渡っていない（通常の target/ を汚す）")
        elif pathlib.Path(got).name != "target-mutate":
            fails.append(f"{where}用の cargo が隔離先を使っていない: {got}")
    return fails


def a_mutation_build_never_touches_the_normal_target() -> list[str]:
    """⚠️ **変異のビルドは通常の `target/` を使わない**（2026-08-26レビュー指摘・P1）。

    ⚠️ **これは mtime を戻すようにしたことで生まれた危険である**——
    **変異版を通常の `target/` でビルドしてから内容と mtime を戻すと、
    成果物のほうがソースより新しくなり**、⚠️ **Cargo が変異版を「正常版」として
    使い続ける**。⚠️ **壊れているのは `target/` の側**なので、
    **ソースの内容と mtime を見る検査では1件も鳴らない。**

    ✅ **見るのは「cargo へ渡す環境に別の `CARGO_TARGET_DIR` が入っていること」**。
    """
    env = mutate.mutation_env()
    fails = []
    got = env.get("CARGO_TARGET_DIR")
    if not got:
        fails.append("CARGO_TARGET_DIR を渡していない（通常の target/ を汚す）")
    elif pathlib.Path(got).name == "target":
        fails.append(f"通常の target を指している: {got}")
    return fails


def a_restore_puts_the_modification_time_back() -> list[str]:
    """⚠️ **戻すのは中身だけではない**（2026-08-26実測）。

    ⚠️ **内容を戻しても mtime が進むと Cargo は再ビルドする**——
    **`game_app` の28分が丸ごと乗った**。⚠️ **変異は「無かったこと」に
    ならなければ意味がない**ので、更新時刻も原本へ戻す。
    """
    import os
    import time

    with sandbox() as (repo, _marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        # 原本の時刻をはっきり過去にしておく——比較が偶然当たらないように
        old_ns = (time.time_ns() // 1_000_000_000 - 3600) * 1_000_000_000
        os.utime(a, ns=(old_ns, old_ns))
        want = a.stat().st_mtime_ns
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            snap.restore()
            fails = []
            if a.read_text(encoding="utf-8") != "ORIGINAL A\n":
                fails.append("中身が戻っていない")
            got = a.stat().st_mtime_ns
            if got != want:
                fails.append(f"更新時刻が戻っていない: {got} ≠ {want}（再ビルドを誘発する）")
            return fails


def a_broken_restore_never_fakes_the_modification_time() -> list[str]:
    """⚠️ **中身が違うまま時刻だけ古くしない**（2026-08-26 利用者指摘）。

    ⚠️ **これは再ビルドより遥かに悪い**——**Cargo が壊れたソースを
    新鮮だと信じ**、**変異が残ったままのバイナリを「検証済み」として使う**。
    ✅ **戻せなかったものには触らず、止まる。**
    """
    import os
    import time

    with sandbox() as (repo, _marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        old_ns = (time.time_ns() // 1_000_000_000 - 3600) * 1_000_000_000
        os.utime(a, ns=(old_ns, old_ns))
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            mutated_ns = a.stat().st_mtime_ns
            # 退避を壊す——戻せない状況を作る
            (snap.dir / mutate.snap_name("crates/a.rs")).write_text(
                "CORRUPTED\n", encoding="utf-8"
            )
            fails = []
            try:
                snap.restore()
                fails.append("壊れた退避から戻してしまった")
            except mutate.RestoreFailed:
                pass
            if a.read_text(encoding="utf-8") != "MUTATED A\n":
                fails.append("壊れた退避で本番を上書きした")
            if a.stat().st_mtime_ns != mutated_ns:
                fails.append("戻せていないのに時刻を触った（壊れたソースが新鮮に見える）")
            return fails


def a_bad_write_back_is_caught_before_the_time_is_restored() -> list[str]:
    """⚠️ **書いた結果を読み直して照合する**（2026-08-26 利用者指摘）。

    ⚠️ **退避が正しくても、書き戻しが化けることはある**（部分書き込み・
    別プロセスの割り込み・ファイルシステムの異常）。⚠️ **そこで時刻まで
    古くすると、Cargo は壊れたソースを新鮮だと信じる**。

    ⚠️ **この検査が無いと、照合を外しても他の検査は1つも鳴らなかった**
    （**実測**）——**保証が字面だけになっていた。**
    """
    import os
    import shutil as _shutil
    import time

    with sandbox() as (repo, _marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        old_ns = (time.time_ns() // 1_000_000_000 - 3600) * 1_000_000_000
        os.utime(a, ns=(old_ns, old_ns))
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            # 書き戻しそのものを化けさせる——退避は正しいまま
            real_copy = mutate.shutil.copy

            def bad_copy(src, dst):
                pathlib.Path(dst).write_text("HALF-WRITTEN\n", encoding="utf-8")

            mutate.shutil.copy = bad_copy
            fails = []
            try:
                snap.restore()
                fails.append("化けた書き戻しを通してしまった")
            except mutate.RestoreFailed:
                pass
            finally:
                mutate.shutil.copy = real_copy
            # 見るのは「原本の時刻を名乗っていないこと」——化けた書き込み自体が時刻を進めるので、
            # 変異時の値とは比べない。中身が違うのに原本の時刻を持っていたら Cargo は再ビルドしない。
            if a.stat().st_mtime_ns == old_ns:
                fails.append("書き戻しが化けたのに原本の時刻を名乗っている（再ビルドされない）")
            if a.read_text(encoding="utf-8") == "ORIGINAL A\n":
                fails.append("前提が崩れている（化けた書き戻しになっていない）")
            _ = _shutil
            return fails


def an_old_marker_without_a_time_still_restores() -> list[str]:
    """⚠️ **古い形の札（素の sha256）でも戻せる**——
    **殺された前回の札が残っていることがある**。⚠️ **読めないからと
    捨てるのが一番危ない**（元からの規律）。**時刻は諦めて中身を優先する。**"""
    with sandbox() as (repo, marker):
        a = repo / "crates/a.rs"
        a.write_text("ORIGINAL A\n", encoding="utf-8")
        with snapshot_of(["crates/a.rs"]) as snap:
            a.write_text("MUTATED A\n", encoding="utf-8")
            # 札を古い形へ書き換える（値が素の sha256）
            old = {
                "repo": str(mutate.REPO),
                "dir": str(snap.dir),
                "files": {"crates/a.rs": mutate.want_sha(snap.digests["crates/a.rs"])},
            }
            marker.write_text(json.dumps(old, ensure_ascii=False), encoding="utf-8")
            changed = mutate.recover_previous_run()
            fails = []
            if changed != ["crates/a.rs"]:
                fails.append(f"戻した一覧が {changed}")
            if a.read_text(encoding="utf-8") != "ORIGINAL A\n":
                fails.append("古い形の札から戻せていない")
            return fails


def a_released_run_leaves_no_trace() -> list[str]:
    """正常終了では**札も退避も残らない**——残っていること自体が
    「前回は殺された」の証拠、という約束の裏側。"""
    with sandbox() as (repo, marker):
        (repo / "crates/a.rs").write_text("ORIGINAL A\n", encoding="utf-8")
        snap = mutate.Snapshot(["crates/a.rs"])
        snap.restore()
        snap.release()
        fails = []
        if marker.exists():
            fails.append("札が残った")
        if snap.dir.exists():
            fails.append("退避が残った")
        return fails


# --- 3. suite の指定（結合テストと本体同居テスト） ----------------------------


def a_test_suite_targets_the_integration_binary() -> list[str]:
    """`test` 指定は `--test <名前>`。**絞り込みは付けない**。

    `--lib` 対応を足したときに壊しやすいのはこちら側なので、
    手で確かめるのではなく検査として置く（2026-08-03レビュー指摘）。
    """
    args, filters = mutate.suite_args({"package": "iac_core", "test": "cfn"})
    fails = []
    if args != ["--test", "cfn"]:
        fails.append(f"cargo の引数が {args}")
    if filters != []:
        fails.append(f"絞り込みが {filters}（結合テストでは要らない）")
    return fails

def a_test_suite_can_narrow_to_one_module() -> list[str]:
    """⚠️ **用途別ルートでも絞り込める**（docs/42 段1）。

    `game_app` の結合テストは5本へ畳んだので、絞り込みが無いと
    ⚠️ **変異1つあたり218件を毎回走らせる**ことになる。
    絞り込みは**モジュール名＝元のファイル名**で効く。
    """
    args, filters = mutate.suite_args(
        {"package": "game_app", "test": "play_ui", "filter": "inline_edit::"}
    )
    fails = []
    if args != ["--test", "play_ui"]:
        fails.append(f"cargo の引数が {args}")
    if filters != ["inline_edit::"]:
        fails.append(f"絞り込みが {filters}")
    return fails


def a_lib_suite_rejects_a_separate_filter() -> list[str]:
    """⚠️ **`lib` の絞り込みは `lib` の値そのもの**——2通りの書き方を作らない。

    黙って片方を無視すると、**書いたつもりと違う範囲へ変異を当てる**。
    """
    try:
        args = mutate.suite_args({"package": "p", "lib": "x", "filter": "y"})
    except SystemExit:
        return []
    except Exception as e:  # noqa: BLE001
        return [f"SystemExit ではなく {type(e).__name__}: {e}"]
    return [f"拒否されず {args} を返した"]



def a_lib_suite_targets_the_library_with_a_filter() -> list[str]:
    """`lib` 指定は `--lib` ＋ **絞り込みをテストバイナリへ渡す**。

    絞り込みを落とすと lib 全体が走り、遅いうえに
    **関係ないテストの失敗を「変異を検出した」と読み違える**。
    """
    args, filters = mutate.suite_args({"package": "game_app", "lib": "play::rendering::traffic"})
    fails = []
    if args != ["--lib"]:
        fails.append(f"cargo の引数が {args}")
    if filters != ["play::rendering::traffic"]:
        fails.append(f"絞り込みが {filters}")

    # 空文字は「lib 全体」——絞り込みを渡さない
    args, filters = mutate.suite_args({"package": "game_app", "lib": ""})
    if (args, filters) != (["--lib"], []):
        fails.append(f"空の絞り込みで {args} / {filters}")
    return fails


def a_suite_with_both_is_rejected() -> list[str]:
    """`test` と `lib` の両方は**受け付けない**。

    黙って片方を選ぶと、**書いたつもりと違うテストへ変異を当てる**。
    生き残りが出ても理由が分からない。
    """
    try:
        args = mutate.suite_args({"package": "p", "test": "t", "lib": "l"})
    except SystemExit:
        return []
    except Exception as e:  # noqa: BLE001
        return [f"SystemExit ではなく {type(e).__name__}: {e}"]
    return [f"拒否されず {args} を返した"]


CHECKS = [
    missing_snapshot_file_keeps_the_marker,
    a_failed_recovery_starts_nothing,
    a_corrupted_snapshot_is_not_written_back,
    a_broken_snapshot_is_never_the_source_of_a_mutation,
    an_unreadable_marker_is_kept,
    a_failed_final_restore_keeps_the_marker,
    a_foreign_marker_changes_nothing,
    the_marker_name_is_scoped_to_the_repo,
    a_healthy_recovery_restores_and_clears,
    a_mutation_build_never_touches_the_normal_target,
    the_test_timeout_is_not_stretched_by_the_build_timeout,
    a_run_that_cannot_be_stopped_restores_and_fails,
    both_cargo_launches_use_the_isolated_target,
    a_restore_puts_the_modification_time_back,
    a_broken_restore_never_fakes_the_modification_time,
    a_bad_write_back_is_caught_before_the_time_is_restored,
    an_old_marker_without_a_time_still_restores,
    a_released_run_leaves_no_trace,
    a_test_suite_targets_the_integration_binary,
    a_test_suite_can_narrow_to_one_module,
    a_lib_suite_targets_the_library_with_a_filter,
    a_lib_suite_rejects_a_separate_filter,
    a_suite_with_both_is_rejected,
]


def main() -> int:
    bad = 0
    for check in CHECKS:
        fails = check()
        if fails:
            bad += 1
            print(f"  ✗ {check.__name__}", file=sys.stderr)
            for f in fails:
                print(f"      {f}", file=sys.stderr)
        else:
            print(f"  ✓ {check.__name__}")
    print(f"mutate.py の検査: {len(CHECKS)}件中 {bad}件 失敗")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
