#!/usr/bin/env bash
# この道具が起動したエミュレーターだけを止める（名前で特定する）。
# 停止すると、エミュレーター内のリソースと ~/.aws/emulator/<port>/ の一時ファイルは消える。
set -euo pipefail
NAME="${EMU_CONTAINER:-aws-emulator}"
if docker ps --format '{{.Names}}' | grep -qx "$NAME"; then
  docker stop "$NAME" >/dev/null && echo "停止: $NAME"
else
  echo "起動していない: $NAME"
fi
