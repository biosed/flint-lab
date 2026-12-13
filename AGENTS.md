# Working on Flint Lab

Flint Lab runs an OpenWrt userspace and touchscreen in a disposable ARM64 VM. Keep the desktop portable and the physical router outside the test loop.

## Code map

- `src/main.rs` handles startup, CLI smoke tests and gestures.
- `src/ui.rs` owns the native egui window, background jobs and session lifetime.
- `src/desk.rs` draws network forms and the export preview. `src/bench.rs` talks to the guest on loopback. `guest/flint.uc` and `guest/pair` provide local checks.
- `src/machine.rs` verifies downloads, reads the firmware archive, runs QEMU and transports frames and touch input.
- `src/config.rs` translates a small subset of UCI backup settings into a new archive.
- `guest/init` prepares a RAM filesystem inside the VM. `guest/lab` and `guest/profile` configure demo and imported sessions. `guest/check` reports UCI and firewall status.
- `guest/display.c` connects the image's LVGL module to the virtual display. Update both sides of the protocol together.
- `tools/` builds the Linux guest runtime. The desktop locates it beside the executable.

## Boundaries

Keep firmware read-only. Parse only expected archive entries with bounded reads. Do all guest filesystem preparation inside QEMU. Keep forwarding on IPv4 loopback with restricted user networking. Preserve signature and checksum verification.

Use synthetic data for tests. Keep real backups, keys, SSIDs, configuration files, firmware, runtime binaries and identifying logs out of commits, screenshots and issues. Keep the importer allowlist narrow. Document skipped sections and add regression coverage when changing it.

## Verification

Run the following from the repository root for Rust changes.

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked -- -D warnings
```

For changes to the VM, panel or importer, follow the [build instructions](README.md#build-from-source) and run the [integration checks](CONTRIBUTING.md#test-a-session). Rebuild the guest after changing any files under `guest/`. Use the same image for before and after comparisons.

Before handing off, review the diff, report the checks actually run and identify any untested platforms. Distinguish a successful cross-target check from a running desktop session.
