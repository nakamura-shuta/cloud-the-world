#!/usr/bin/env bash
# エミュレーターを起動し、正常応答を待つ（docs/69 §3）。
#
#   bash tools/emu/start.sh            # 既にあるイメージで起動（無ければビルド）
#   bash tools/emu/start.sh --rebuild  # 公式 RPM の最新でビルドし直す（版が変わりうる）
#
# ⚠️ 状態はメモリ上だけ。止めると作ったものは全部消える（永続化は無い）。
set -euo pipefail

PORT="${EMU_PORT:-9297}"
NAME="${EMU_CONTAINER:-aws-emulator}"
HERE="$(cd "$(dirname "$0")" && pwd)"
STATE="$HOME/.aws/emulator"

if docker ps --format '{{.Names}}' | grep -qx "$NAME"; then
  echo "既に起動中: $NAME"
else
  if [[ "${1:-}" == "--rebuild" ]] || ! docker image inspect aws-emulator:current >/dev/null 2>&1; then
    arch="$(uname -m)"; [[ "$arch" == "arm64" ]] && arch=aarch64
    docker build --build-arg "ARCH=$arch" -t aws-emulator:current "$HERE"
    ver="$(docker run --rm --entrypoint aws-emulator aws-emulator:current --version | awk '/^Version:/{print $2}')"
    docker tag aws-emulator:current "aws-emulator:$ver"
    echo "ビルドした版: $ver"
  fi
  mkdir -p "$STATE"
  # ⚠️ -p は必ず 127.0.0.1 に限る（公式の注意: 全 NIC に公開しない）
  # ⚠️ テレメトリは切る（既定で ON）
  docker run -d --rm --name "$NAME" \
    --memory=2g --memory-swap=2g \
    -p "127.0.0.1:$PORT:$PORT" \
    -e HOME="$HOME" -v "$STATE:$STATE" \
    aws-emulator:current -p "$PORT" --telemetry off >/dev/null
fi

ca="$STATE/$PORT/ca.pem"
for _ in $(seq 1 30); do
  if [[ -f "$ca" ]] && [[ "$(curl -s -m 2 --cacert "$ca" "https://127.0.0.1:$PORT/__admin/health")" == "ok" ]]; then
    echo "正常応答: https://127.0.0.1:$PORT"
    # ⚠️ `| head -1` にしない——読むのをやめると SIGPIPE で失敗し、pipefail でスクリプトごと黙って落ちる（2026-11-16）
    docker exec "$NAME" aws-emulator --version | sed -n 1p
    exit 0
  fi
  sleep 1
done
echo "⛔ 30秒待っても正常応答が無い" >&2
docker logs "$NAME" 2>&1 | tail -20 >&2
exit 1
