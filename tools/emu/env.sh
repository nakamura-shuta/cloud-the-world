# 手で CLI を打つとき用。`source tools/emu/env.sh` で、このシェルだけエミュレーターへ向く。
# ⚠️ 実 AWS の資格情報・プロファイルを消してから向ける（残っていると実 AWS へ行きうる）。
# ⚠️ 向けた後は必ず `aws sts get-caller-identity` で Account が 000000000000 であることを見る。
_emu_port="${EMU_PORT:-9297}"
_emu_dir="$HOME/.aws/emulator/$_emu_port"
unset AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN AWS_PROFILE AWS_VAULT
export AWS_ENDPOINT_URL="https://127.0.0.1:$_emu_port"
export AWS_SHARED_CREDENTIALS_FILE="$_emu_dir/emulator_credentials"
export AWS_CONFIG_FILE="$_emu_dir/config"
export AWS_CA_BUNDLE="$_emu_dir/ca.pem"
export NODE_EXTRA_CA_CERTS="$_emu_dir/ca.pem"
export SSL_CERT_FILE="$_emu_dir/ca.pem"
export AWS_EC2_METADATA_DISABLED=true
export AWS_DISABLE_HOST_PREFIX_INJECTION=true
export AWS_REGION="${EMU_REGION:-ap-northeast-1}"
export AWS_DEFAULT_REGION="$AWS_REGION"
export AWS_PAGER=""
unset _emu_port _emu_dir
