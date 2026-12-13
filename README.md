# Flint Lab

[![Build Flint Lab](https://github.com/biosed/flint-lab/actions/workflows/build.yml/badge.svg)](https://github.com/biosed/flint-lab/actions/workflows/build.yml) · [MIT License](LICENSE) · [Contributing](CONTRIBUTING.md)

Try an OpenWrt build for the **GL.iNet Flint 4 (GL-BE14000)** before flashing your router. Flint Lab runs the firmware's touchscreen interface in a native Rust window and opens its LuCI admin page in your browser. Build a network, pair it with WireGuard, check the guest and export a profile to compare across builds. Each session runs in a disposable ARM64 virtual machine.

This independent community project supports panel-enabled OpenWrt images. GL.iNet stock firmware, physical radios and live VPN paths are outside the emulator's scope.

![Flint Lab running the touchscreen, network controls and guest checks on a demo configuration](assets/flint-lab-desktop.png)

## Getting started

Choose a desktop archive from [the latest release](https://github.com/biosed/flint-lab/releases/latest), or [build from source](#build-from-source). Archives contain the native executable, documentation and guest build scripts. Install QEMU, curl and gpgv separately. You can run Flint Lab without Chromium or a physical router.

Check the archive against the release's `SHA256SUMS` with `sha256sum` on Linux, `shasum -a 256` on macOS or `Get-FileHash -Algorithm SHA256` on Windows. Extract it and open a terminal in the folder containing the executable. **Upgrading from v0.2? Rebuild the guest for WireGuard and the new checks.** Build the guest once with Docker in Linux container mode, using a builder that supports linux/amd64.

```sh
docker build --platform linux/amd64 -f tools/Guest.Dockerfile --output type=local,dest=runtime .
```

This downloads the OpenWrt build tools and produces `runtime/arm.kernel` and `runtime/guest.cpio`. You can also use the [Linux guest build](#build-from-source) and copy these two files to the target machine. Run `./flint-lab` or `.\flint-lab.exe` from the extracted folder. Keep the runtime beside the executable. Desktop archives are unsigned.

| Host | Status |
| --- | --- |
| Linux ARM64 | Desktop, LuCI, configuration import and touch tested with KVM and software emulation |
| Linux x86-64 | Rust build and unit test in CI, QEMU smoke test configured |
| Windows and macOS | Windows x86-64 and Apple Silicon builds tested in CI, interactive sessions still need native testing |

## Try a configuration

1. Install QEMU with `qemu-system-aarch64` and user networking (SLIRP). Put it on PATH. The snapshot downloader also needs `curl` and `gpgv`. Keep the executable and its `runtime` folder together.
2. Select **Download latest** for the [OpenWrt snapshot](https://downloads.openwrt.org/snapshots/targets/mediatek/filogic/), or **Import .bin** for a trusted panel-enabled GL-BE14000 OpenWrt SquashFS sysupgrade image up to 96 MiB. GL.iNet vendor firmware and factory images are unsupported.
3. Choose **Load backup** and select a Flint Lab export or a local sysupgrade `.tar.gz` containing `etc/config/network`. Read **View import report**. Without a backup you get demo settings.
4. Choose **Start session**. Tap the clock, then drag or use Previous and Next. Click **Open LuCI** to use the VM in your default browser. Standard OpenWrt snapshots start with user `root` and an empty password. A custom build may set its own. Never enter your actual router password.
5. Choose **+ Network**. For example, use `studio`, `192.168.53.1/24` and the optional SSID `Studio Test`. This creates an isolated bridge, a DHCP pool (.100–.199), a firewall zone and DNS/DHCP rules. Use a unique subnet and a name with up to 12 letters, numbers or underscores. The SSID can contain hyphens.
6. Choose **+ WireGuard**, name the interface and enter a tunnel address such as `10.9.0.2/32`. To add a peer, enter its public key, host, port and comma-separated Allowed IPs. The guest generates its own temporary keys. Use a documentation IP like `192.0.2.5` for offline tests. A hostname can fail to resolve in the isolated guest.
7. For a regional network, include `0.0.0.0/0` in Allowed IPs and choose `studio` under **Route LAN via tunnel (IPv4)**. This creates a separate routing table, an incoming-interface rule, a default route and firewall forwarding with masquerading. Only unpaired static bridges with their own matching zone are offered. Repeat with a different LAN, subnet and tunnel for another region. Review DNS, IPv6 and failure handling separately.
8. **Start** and **Stop** change runtime state. WireGuard starts down on the next boot. **Run checks** runs `fw4 check` and verifies a handshake between two temporary WireGuard interfaces on loopback. A green check says nothing about your provider, exit location, routing policy or remote peer. Use LuCI for detailed edits, select **Save & Apply** there and **Refresh** here. The network panel requires the standard guest root account with an empty password.
9. Choose **Preview & export**, check the UCI text, then **Save configuration archive** to a new filename. In demo sessions the LAN baseline is included. Select **Include sample networks in export** if you edited the demo IoT, Wi-Fi or WireGuard entries and want to keep them. The archive reflects applied settings at preview time. Reopen the preview after further edits.
10. **Stop session** discards the VM. Remove the old configuration if present, then **Load backup** with your exported `.tar.gz` and start a fresh session. The firmware cache persists between sessions.

**Treat the export as a lab profile for reloading or manual migration.** It contains the supported subset of the four UCI files below. Never restore it directly to a router. Review physical device bindings, routes and firewall rules, and supply your own passwords and keys on the destination. Keep the archive private because SSIDs, public keys, endpoints and addresses can identify a network.

## What is actually tested

The selected image supplies userspace, ucode, LVGL and the panel UI. A generic [OpenWrt ARM kernel](https://downloads.openwrt.org/snapshots/targets/armsr/armv8/) and matching modules run on QEMU virt. The guest mounts the input read-only, copies it to RAM, and substitutes a virtual touchscreen for the physical display. The adapter targets the current panel API and LVGL 9.3. A compatible LuCI supplement is copied in when missing. Rolling snapshots can change these APIs. A boot marker checks that UCI reads four packages. The firewall indicator reports the result of `fw4 check` at boot, before any edits.

| Backup input | Lab behaviour |
| --- | --- |
| network | Selected interface and device settings, static addresses and bridge definitions. The VM owns loopback and an extra management interface. Selected routes and routing rules are retained. Physical port membership and switch configuration are omitted. Non-static uplinks are disabled at boot. |
| wireless | Selected radio and interface fields including SSIDs, networks, encryption modes, isolation and bands. Synthetic Wi-Fi passwords. Vendor driver settings and multi-link sections are skipped. |
| dhcp | Pool settings with a fresh dnsmasq configuration. No reservations, scripts or DNS overrides. |
| firewall | Selected defaults, zones, rules, redirects and forwarding settings. No include files or custom command arguments. A separate management zone allows local access. |
| VPN | Standard WireGuard addresses, public peers, endpoints and Allowed IPs. Fresh guest keys and manual start. Private and preshared keys and vendor-specific policies are omitted. |

The report counts skipped section types within these four packages. Other files and unlisted options are ignored. The parser supports conventional single-line UCI declarations. Scripts, accounts and system passwords are never restored from a backup. SSIDs, addresses and rule names remain private data. Use trusted firmware and backups on a trusted computer. Only a filtered copy is passed to the guest via a temporary read-only disk. Abrupt termination can leave temporary files. Do not share VM exports or use them to restore hardware.

Hardware Wi-Fi association, radio performance, switch behaviour, external VPN paths, bootloader and physical display drivers require real hardware. Interfaces without a radio may be absent from LuCI's Wireless page even when their UCI entries are present. Changes to management or firewall settings can break access until the next session. LuCI and panel ports bind to IPv4 loopback with restricted QEMU networking. Other local processes can reach these ports.

## Build from source

Use current stable Rust and Cargo. The Linux x86-64 guest builder creates two portable files. On Windows or macOS, build the guest on Linux or in WSL2 and copy both files into a local `runtime` directory. The app itself builds on the target OS. Start in a fresh clone.

```sh
git clone https://github.com/biosed/flint-lab.git
cd flint-lab
```

On Ubuntu Linux x86-64 install dependencies and build the runtime with an ordinary user account.

```sh
sudo apt-get update
sudo apt-get install build-essential gcc-aarch64-linux-gnu libc6-dev-arm64-cross gawk gettext libncurses-dev zlib1g-dev file rsync unzip wget python3 zstd cpio fakeroot curl gpgv qemu-system-arm libxkbcommon-dev libwayland-dev libgl1-mesa-dev
bash tools/build-guest.sh
```

The script verifies the ARM ImageBuilder against signed SHA-256 sums, builds a generic root and packages the kernel and initramfs. When working on the guest, rerun `bash tools/pack.sh /absolute/path/to/built-imagebuilder` to reuse its build tree. On Linux ARM64 the x86-64 builder requires working x86-64 emulation.

Build the desktop executable on Linux or macOS with a C toolchain. On macOS install QEMU and GnuPG, for example via `brew install qemu gnupg`. Launch from a terminal with these tools on PATH.

```sh
cargo build --locked --release
mkdir -p target/release/runtime
cp runtime/arm.kernel runtime/guest.cpio target/release/runtime/
target/release/flint-lab
```

On Windows use Rust with Visual Studio C++ Build Tools, QEMU for Windows, curl and GnuPG with gpgv. Put their executables on PATH in PowerShell.

```powershell
cargo build --locked --release
New-Item -ItemType Directory -Force target/release/runtime
Copy-Item runtime/arm.kernel,runtime/guest.cpio target/release/runtime/
.\target\release\flint-lab.exe
```

Linux ARM64 uses KVM when accessible. Set `FLINT_LAB_TCG=1` for software emulation. Other hosts use software emulation by default. Allow several minutes for startup. CI builds the three desktop platforms and runs the VM smoke test on Linux.

## Testing and contributions

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked -- -D warnings
target/release/flint-lab --smoke-latest
target/release/flint-lab --smoke firmware.bin backup.tar.gz
target/release/flint-lab --smoke-bench firmware.bin
target/release/flint-lab --config backup.tar.gz --start
```

The smoke test checks the LuCI response and a framebuffer change after a gesture. The two display tests accept an optional backup. The separate `--smoke-bench` command checks network creation, routing, WireGuard and an export/reload cycle with synthetic settings. See [CONTRIBUTING.md](CONTRIBUTING.md) for issue reports and pull requests. [AGENTS.md](AGENTS.md) maps the code and describes the project’s testing and privacy conventions.

## Licensing and provenance

Flint Lab’s original source and documentation are available under the [MIT License](LICENSE). Third-party software, keys and firmware retain their respective licenses.

The included OpenWrt verification key comes from the [OpenWrt keyring](https://github.com/openwrt/keyring/blob/master/gpg/0x1D53D1877742E911.asc). Firmware downloads are checked against signed SHA-256 lists. Imported files are user supplied and are not authenticated. QEMU, [OpenWrt](https://github.com/openwrt/openwrt), [LuCI](https://github.com/openwrt/luci) and the [panel UI](https://github.com/blogic/glinet-panel-ui) are independent projects. The [release guide](RELEASING.md) covers packaging and draft review. The source archive excludes firmware, runtime binaries and personal configuration. Retain the matching source, build inputs and notices for any third-party components you distribute.
