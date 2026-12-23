# AWS Emulator（AWS 公式のローカル API エミュレーター）を Docker で動かす。
# macOS / Windows は Docker が公式の経路（ネイティブパッケージは Linux のみ）。
# 公式は完成済みイメージを配っていないので、公式 RPM から自分でビルドする。
#
# ARCH は start.sh が `uname -m` から渡す（aarch64 / x86_64）。
# ⚠️ URL は LTS/latest で版を固定できない——start.sh がビルド後の版を読み、
#    イメージに `aws-emulator:<版>` のタグを付けて、以後はそのタグで起動する。
FROM public.ecr.aws/amazonlinux/amazonlinux:2023-minimal
ARG ARCH=aarch64
ADD https://downloads.aws.com/aws-emulator/packages/aws-emulator/LTS/latest/aws-emulator-${ARCH}.rpm /tmp/aws-emulator.rpm
RUN rpm -i /tmp/aws-emulator.rpm && rm /tmp/aws-emulator.rpm \
    && mkdir -p /home/emulator && chown 1000 /home/emulator
USER 1000
ENV HOME=/home/emulator
EXPOSE 9297
# コンテナ内では 0.0.0.0 で待つ（ポート転送のため）。
# ホスト側の公開は start.sh が 127.0.0.1 に限定する。
ENTRYPOINT ["aws-emulator", "-b", "0.0.0.0"]
