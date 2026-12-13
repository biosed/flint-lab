# Preparing a Flint Lab release

The [Prepare release workflow](https://github.com/biosed/flint-lab/actions/workflows/release.yml) creates a draft. Publication is a separate manual step.

1. Choose a version. Update `Cargo.toml`, refresh `Cargo.lock` with `cargo check`, and write `releases/vX.Y.Z.md`. Describe the setup steps, platform coverage and outstanding limitations.
2. Review the diff, run the checks in [CONTRIBUTING.md](CONTRIBUTING.md), and merge to main.
3. Select **Run workflow** on main with the version prefixed by `v`, or run the following command using the matching version.

```sh
gh workflow run release.yml --ref main -f version=v0.3.0
```

A push of a matching `v*` tag also triggers the workflow. Choose one trigger per release. The manual path targets the exact commit of the workflow run. Pushing a tag makes that tag public immediately.

4. Watch the run. Each platform tests and builds with the lockfile. Linux x86-64 also extracts its archive, builds the guest from the packaged scripts and checks a signed snapshot, LuCI, touchscreen input, network creation, WireGuard, routing and export/reload. Only the draft job can write releases.
5. Review the [draft](https://github.com/biosed/flint-lab/releases), its target commit, release notes, four desktop archives and `SHA256SUMS`. Download all five assets into an empty directory and run `sha256sum --check SHA256SUMS` there. Confirm that each archive has the expected executable, notices and build scripts. Test on native hosts where possible. Record any untested platforms.
6. When ready, choose **Publish release** in the GitHub draft editor. The workflow never publishes automatically.

If a job fails, inspect the job log and retry failed jobs for transient failures. A new run refuses to overwrite an existing draft or release. Check for a partial draft if an upload failed. Never replace a published tag to fix a build.

## Local packaging

Run `cargo build --locked --release`, then `python3 tools/package.py v0.3.0` with the current version. The script packages the native executable from Cargo's target directory and an explicit file list in `dist/`. The compiled guest, firmware downloads and user configuration are excluded.
