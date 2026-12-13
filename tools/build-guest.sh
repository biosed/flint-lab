#!/usr/bin/env bash
# OpenWrt publishes this ImageBuilder for Linux x86-64.
set -euo pipefail
cd "$(dirname "$0")/.."
project="$PWD"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
url=https://downloads.openwrt.org/snapshots/targets/armsr/armv8
builder=openwrt-imagebuilder-armsr-armv8.Linux-x86_64
for file in sha256sums sha256sums.asc "$builder.tar.zst"; do
    curl -q --proto =https -fsS --retry 2 -o "$file" "$url/$file"
done
gpgv --keyring "$project/assets/openwrt.gpg" sha256sums.asc sha256sums
awk -v file="*$builder.tar.zst" '$2 == file' sha256sums | sha256sum --check -
tar --zstd -xf "$builder.tar.zst"
make -C "$builder" image PROFILE=generic \
    PACKAGES='luci luci-proto-wireguard kmod-fs-squashfs kmod-wireguard wireguard-tools kmod-veth' \
    CONFIG_TARGET_ROOTFS_EXT4FS= CONFIG_TARGET_ROOTFS_SQUASHFS=
bash "$project/tools/pack.sh" "$tmp/$builder"
