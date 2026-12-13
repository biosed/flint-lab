"""Package a native release from an explicit list of files. Run at repo root."""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def cargo(*args):
    return subprocess.check_output(["cargo", *args], text=True)


def notices(packages, dest):
    """Collect license texts for Rust dependencies and the embedded fonts."""
    lines = ["Rust dependencies and upstream source archives", ""]
    tree = cargo("tree", "--locked", "--prefix", "none", "--format", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines()}
    for pkg in packages:
        name, version = pkg["name"], pkg["version"]
        if not pkg["source"] or (name, f"v{version}") not in used:
            continue
        base = Path(pkg["manifest_path"]).parent
        lines += [
            f"{name} {version}  {pkg['license']}",
            f"https://crates.io/api/v1/crates/{name}/{version}/download",
        ]
        docs = [p for p in base.iterdir() if p.name.lower().startswith(
            ("license", "licence", "notice", "copying", "copyright"))]
        if name == "epaint_default_fonts":
            docs.extend((base / "fonts").glob("*.txt"))
        for path in sorted(docs):
            if path.is_file() and not path.is_symlink():
                lines += ["", path.name, path.read_text(encoding="utf-8", errors="replace")]
        lines.append("")
    dest.write_text("\n".join(lines), encoding="utf-8")


def main():
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    metadata = json.loads(cargo("metadata", "--locked", "--format-version", "1",
                                "--filter-platform", host))
    project = next(p for p in metadata["packages"] if p["id"] == metadata["resolve"]["root"])
    version = "v" + project["version"]
    if sys.argv[1:] != [version]:
        raise SystemExit(f"Expected version {version}")
    platforms = {
        "aarch64-unknown-linux-gnu": "linux-arm64",
        "x86_64-unknown-linux-gnu": "linux-x86_64",
        "aarch64-apple-darwin": "macos-arm64",
        "x86_64-pc-windows-msvc": "windows-x86_64",
    }
    platform = platforms[host]
    windows = platform.startswith("windows")
    executable = "flint-lab.exe" if windows else "flint-lab"
    binary = Path(metadata["target_directory"]) / "release" / executable
    stem = f"flint-lab-{version}-{platform}"
    Path("dist").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        root = Path(work) / stem
        root.mkdir()
        shutil.copy2(binary, root / executable)
        files = [
            "LICENSE", "README.md", "AGENTS.md", "CONTRIBUTING.md", "RELEASING.md", "assets/openwrt.gpg", "assets/flint-lab.png", "assets/flint-lab-desktop.png",
            "guest/check", "guest/display.c", "guest/init", "guest/lab",
            "guest/pair", "guest/flint.uc", "guest/flint.json", "guest/network", "guest/profile", "guest/wireless",
            "tools/build-guest.sh", "tools/pack.sh", "tools/Guest.Dockerfile",
            "tools/Guest.Dockerfile.dockerignore",
        ]
        for name in files:
            path = Path(name)
            if path.is_symlink() or not path.is_file():
                raise SystemExit(f"Unexpected input {name}")
            (root / path).parent.mkdir(exist_ok=True)
            shutil.copy2(path, root / path)
        notices(metadata["packages"], root / "THIRD-PARTY.txt")
        print(shutil.make_archive(str(Path("dist") / stem),
                                  "zip" if windows else "gztar", work, stem))


if __name__ == "__main__":
    main()
