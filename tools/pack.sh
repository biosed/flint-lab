#!/usr/bin/env bash
# Run on Linux after ImageBuilder, without root.
set -euo pipefail
cd "$(dirname "$0")/.."
ib=$(realpath "$1")
out="$PWD/runtime"
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$ib"/build_dir/target-*/linux-*/generic-kernel.bin "$out/arm.kernel"
cp -a "$ib"/build_dir/target-*/root-armsr "$tmp/root"
root="$tmp/root"
mkdir -p "$root/lab/luci"
install -m755 guest/init "$root/init"
cp guest/{lab,network,wireless,profile,check,pair,flint.uc,flint.json} "$root/lab/"
# Bind to the firmware's stripped LVGL module by its run-time name.
cc=aarch64-linux-gnu-gcc
if [[ $(uname -m) == aarch64 ]]; then cc=gcc; fi
# The host headers may emit glibc-only __*_chk calls. The guest uses musl.
flags=(-shared -nostdlib -O2 -fPIC -fno-stack-protector -U_FORTIFY_SOURCE)
"$cc" "${flags[@]}" -x c /dev/null -Wl,-soname,/usr/lib/ucode/lv.so -o "$tmp/lv.so"
"$cc" "${flags[@]}" -Wall guest/display.c -Wl,--no-as-needed "$tmp/lv.so" -o "$root/lab/virtualpanel.so"
cd "$root"
# Include a supplement for snapshots that ship without LuCI.
for list in lib/apk/packages/{luci*,cgi-io,libluci*,libiwinfo*,rpcd*,ucode-mod-log,ucode-mod-html,uhttpd*}.list; do
    while read -r path; do
        [[ -f .$path || -L .$path ]] && cp -a --parents ".$path" lab/luci/
    done < "$list"
done
cp -a --parents etc/rc.d/{S50uhttpd,S80ucitrack} lab/luci/
mkdir -p lab/wg
for list in lib/apk/packages/{wireguard-tools,luci-proto-wireguard}.list; do
    while read -r path; do
        [[ -f .$path || -L .$path ]] && cp -a --parents ".$path" lab/wg/
    done < "$list"
done
fakeroot -- sh -ec 'mknod dev/console c 5 1; find . -print0 | LC_ALL=C sort -z | cpio --null -o -H newc -R 0:0' > "$out/guest.cpio"
