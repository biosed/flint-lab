# Contributing to Flint Lab

A useful contribution starts with a firmware version, an expected result and a way to reproduce it. Changes to backup translation, Linux guest startup, the touchscreen and desktop portability are welcome.

## Report a problem

[Open an issue](https://github.com/biosed/flint-lab/issues/new) with your OS and CPU architecture, QEMU version, Flint Lab commit, image name or SHA-256, acceleration mode, steps and expected and actual results. Say whether the same problem occurs with demo settings. Include only the relevant redacted error.

Use invented networks when sharing examples. Router backups, logs, screenshots and LuCI exports can contain credentials, addresses and identifying details. For a sensitive security issue, use the repository's private vulnerability reporting option if available. Keep sensitive details out of public issues.

## Make a change

1. Fork the repository, clone your fork and create a topic branch from `main`.
2. Follow the [build instructions](README.md#build-from-source). Rust unit tests work without QEMU or guest files.
3. Keep the change focused. Add a regression test for new importer behaviour, including fields that should stay out of the guest. Update the README if users will see a change.
4. Run the checks below. Commit the lockfile with dependency changes.
5. Open a pull request describing what changed, how you tested it and which platforms you used. List any remaining limitations.

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked -- -D warnings
git diff --check
```

## Test a session

Use a trusted GL-BE14000 OpenWrt sysupgrade image. The first command downloads the current snapshot. The second runs a local build and optionally loads a synthetic backup.

```sh
target/release/flint-lab --smoke-latest
target/release/flint-lab --smoke /path/to/firmware.bin /path/to/demo.tar.gz
target/release/flint-lab --smoke-bench /path/to/firmware.bin
```

The third command creates a synthetic LAN and Wi-Fi entry, pairs it to WireGuard, checks the guest route and local handshake, then exports and reloads a profile in a new guest. Verify that only intended settings appear in the export and that reserved interfaces stay hidden.

Check the LuCI response, firewall result and display change. For UI changes, start a session, tap and swipe the display, open LuCI and edit a demo setting. Stop and start again to check that changes were discarded. For importer changes, compare the report with the guest's UCI entries. A successful boot alone cannot establish that the settings were translated correctly.

## License

Contributions to Flint Lab are made under the [MIT License](LICENSE). Keep third-party notices and document the origin of any new assets. Leave generated firmware and guest binaries out of the repository.
