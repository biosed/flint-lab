use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::{TempDir, tempdir};

const BUNDLED: &str = "openwrt-mediatek-filogic-glinet_gl-be14000-squashfs-sysupgrade.bin";
pub const LIMIT: usize = 96 * 1024 * 1024;
const BASE: &str = "https://downloads.openwrt.org/snapshots/targets/mediatek/filogic";
const FRAME: usize = 320 * 240 * 2;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn run(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("Starting {:?}", command.get_program()))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        bail!("{}", message.lines().last().unwrap_or("Command failed"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn download() -> Result<Vec<u8>> {
    let dir = tempdir()?;
    let key = dir.path().join("openwrt.gpg");
    fs::write(&key, include_bytes!("../assets/openwrt.gpg"))?;
    let fetch = |file: &str| -> Result<()> {
        run(Command::new("curl").current_dir(dir.path()).args([
            "-q",
            "-fsS",
            "--proto",
            "=https",
            "--max-time",
            "80",
            "--max-filesize",
            "100663296",
            "--retry",
            "1",
            "-o",
            file,
            &format!("{BASE}/{file}"),
        ]))?;
        Ok(())
    };
    fetch("sha256sums")?;
    fetch("sha256sums.asc")?;
    run(Command::new("gpgv")
        .arg("--keyring")
        .arg(key)
        .arg(dir.path().join("sha256sums.asc"))
        .arg(dir.path().join("sha256sums")))
    .context("OpenWrt signature verification failed")?;
    let hashes = fs::read_to_string(dir.path().join("sha256sums"))?;
    let expected = hashes
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(" *")?;
            (name == BUNDLED).then_some(hash)
        })
        .context("The snapshot has no Flint 4 sysupgrade image")?;
    fetch(BUNDLED)?;
    let bytes = fs::read(dir.path().join(BUNDLED))?;
    ensure!(
        digest(&bytes) == expected,
        "Snapshot checksum mismatch. Retry after the mirror updates."
    );
    Ok(bytes)
}

pub fn library() -> Result<PathBuf> {
    let dir = directories::ProjectDirs::from("org", "FlintLab", "Flint Lab")
        .context("No user data folder")?
        .data_local_dir()
        .join("firmware");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn import(path: &Path) -> Result<PathBuf> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    store(&bytes, "local")
}

pub fn store(bytes: &[u8], source: &str) -> Result<PathBuf> {
    extract(bytes, std::io::sink())?;
    let dir = library()?;
    let hash = digest(bytes);
    for kind in ["snapshot", "local"] {
        if source == "snapshot" && kind == "local" {
            continue;
        }
        let path = dir.join(format!("{kind}-{}.bin", &hash[..16]));
        if path.is_file() && fs::read(&path)? == bytes {
            return Ok(path);
        }
    }
    let path = dir.join(format!("{source}-{}.bin", &hash[..16]));
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(&path)?;
    Ok(path)
}

// Never unpack paths, links or device nodes from an imported tar on the host.
fn extract(bytes: &[u8], mut target: impl Write) -> Result<u64> {
    ensure!(bytes.len() <= LIMIT, "Image exceeds 96 MiB");
    let mut tar = tar::Archive::new(bytes);
    for item in tar.entries()?.raw(true) {
        let mut item = item.context("Choose a GL-BE14000 OpenWrt sysupgrade .bin")?;
        if item.path_bytes().as_ref() != b"sysupgrade-glinet_gl-be14000/root" {
            continue;
        }
        let len = item.size();
        ensure!(
            item.header().entry_type().is_file() && (1024..=LIMIT as u64).contains(&len),
            "Invalid root filesystem"
        );
        let mut magic = [0; 4];
        item.read_exact(&mut magic)?;
        ensure!(&magic == b"hsqs", "Expected SquashFS firmware");
        target.write_all(&magic)?;
        ensure!(
            std::io::copy(&mut item, &mut target)? == len - 4,
            "Truncated image"
        );
        return Ok(len);
    }
    bail!("Expected GL-BE14000 OpenWrt squashfs-sysupgrade.bin")
}

fn runtime() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let path = exe.parent().unwrap().join("runtime");
    ensure!(
        path.join("guest.cpio").is_file() && path.join("arm.kernel").is_file(),
        "Missing runtime beside the executable. Install the guest files as described in README.md."
    );
    Ok(path)
}
fn ports() -> Result<(u16, u16)> {
    let first = TcpListener::bind("127.0.0.1:0")?;
    let second = TcpListener::bind("127.0.0.1:0")?;
    Ok((first.local_addr()?.port(), second.local_addr()?.port()))
}

pub struct Machine {
    child: Child,
    _dir: TempDir,
    pub luci: u16,
    pub extra_luci: bool,
    pub fw_ok: bool,
    pub frame: Arc<Mutex<(u64, Vec<u8>)>>,
    panel: TcpStream,
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = self.panel.shutdown(Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Machine {
    pub fn boot(
        image: &Path,
        profile: Option<&crate::config::Profile>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Self> {
        let dir = tempdir()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        }
        let runtime = runtime()?;
        let mut bytes = Vec::new();
        File::open(image)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        let disk = File::create(dir.path().join("root.sq"))?;
        let len = extract(&bytes, &disk)?;
        disk.set_len(len.next_multiple_of(4096))?;
        drop(disk);
        drop(bytes);
        let (luci, display) = ports()?;
        let net = format!(
            "user,id=lab,restrict=on,ipv6=off,hostfwd=tcp:127.0.0.1:{display}-10.0.2.15:8089,hostfwd=tcp:127.0.0.1:{luci}-10.0.2.15:80"
        );
        let (cpu, accel) = if cfg!(all(target_os = "linux", target_arch = "aarch64"))
            && std::env::var_os("FLINT_LAB_TCG").is_none()
            && File::open("/dev/kvm").is_ok()
        {
            ("host", "kvm")
        } else {
            ("max", "tcg")
        };
        let program = if cfg!(windows) {
            "qemu-system-aarch64.exe"
        } else {
            "qemu-system-aarch64"
        };
        let local = runtime.join(program);
        let mut command = if local.is_file() {
            let mut c = Command::new(local);
            if cfg!(target_os = "linux") {
                c.env("LD_LIBRARY_PATH", runtime.join("lib64"));
            }
            c
        } else {
            Command::new(program)
        };
        #[cfg(target_os = "linux")]
        command.args([
            "-sandbox",
            "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut kernel_args = String::from("console=ttyAMA0 rdinit=/init loglevel=3");
        if let Some(profile) = profile {
            profile.write(File::create(dir.path().join("profile.tar"))?)?;
            command.args([
                "-drive",
                "if=none,id=settings,file=profile.tar,format=raw,readonly=on",
                "-device",
                "virtio-blk-device,drive=settings,serial=profile",
            ]);
            kernel_args.push_str(" flint_profile=1");
        }
        let mut child = command
            .current_dir(dir.path())
            .args([
                "-machine",
                "virt",
                "-cpu",
                cpu,
                "-accel",
                accel,
                "-m",
                "512",
                "-nodefaults",
                "-display",
                "none",
                "-monitor",
                "none",
                "-serial",
                "file:boot.log",
                "-kernel",
            ])
            .arg(runtime.join("arm.kernel"))
            .arg("-initrd")
            .arg(runtime.join("guest.cpio"))
            .args([
                "-drive",
                "if=none,id=root,file=root.sq,format=raw,readonly=on",
                "-device",
                "virtio-blk-device,drive=root",
                "-netdev",
                &net,
                "-device",
                "virtio-net-device,netdev=lab",
                "-device",
                "virtio-rng-device",
                "-append",
                &kernel_args,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::from(File::create(dir.path().join("qemu.log"))?))
            .spawn()
            .context("Cannot start qemu-system-aarch64. Install QEMU and check PATH")?;
        let start = Instant::now();
        let deadline = start + Duration::from_secs(if accel == "kvm" { 45 } else { 420 });
        let mut last_stage = "";
        let connected = (|| -> Result<_> {
            loop {
                ensure!(
                    !cancel.load(std::sync::atomic::Ordering::Relaxed),
                    "Cancelled"
                );
                if child.try_wait()?.is_some() {
                    bail!(
                        "QEMU exited. {}",
                        fs::read_to_string(dir.path().join("qemu.log"))?
                    );
                }
                thread::sleep(Duration::from_millis(300));
                let log = fs::read(dir.path().join("boot.log")).unwrap_or_default();
                let log = String::from_utf8_lossy(&log);
                // Only report known phases. Raw serial logs can contain user data.
                let stage = if log.contains("FLINT_LAB_BOOTED") {
                    "waiting for the first display frame"
                } else if log.contains("FLINT_LAB_SERVICES") {
                    "checking OpenWrt services"
                } else if log.contains("FLINT_LAB_ROOT") {
                    "starting OpenWrt"
                } else if log.contains("FLINT_LAB_INIT") {
                    "preparing the firmware filesystem"
                } else {
                    "starting the ARM kernel"
                };
                if stage != last_stage {
                    eprintln!("QEMU ({accel}, {}s) {stage}", start.elapsed().as_secs());
                    last_stage = stage;
                }
                ensure!(
                    Instant::now() < deadline,
                    "QEMU timed out while {stage}. Check the guest runtime and QEMU version."
                );
                ensure!(
                    !log.contains("FLINT_LAB_INCOMPATIBLE"),
                    "Incompatible or missing glinet-panel-ui"
                );
                ensure!(
                    !log.contains("Kernel panic"),
                    "Guest could not start this filesystem"
                );
                if !log.contains("FLINT_LAB_BOOTED") {
                    continue;
                }
                ensure!(
                    !log.contains("FLINT_LAB_UCI_ERROR"),
                    "Guest UCI rejected the configuration"
                );
                ensure!(
                    profile.is_none() || log.contains("FLINT_LAB_PROFILE"),
                    "Guest runtime needs an update for profiles"
                );
                let Ok(mut socket) = TcpStream::connect(("127.0.0.1", display)) else {
                    continue;
                };
                socket.set_read_timeout(Some(Duration::from_secs(3)))?;
                let mut first = vec![0; FRAME];
                if socket.read_exact(&mut first).is_ok() {
                    socket.set_read_timeout(None)?;
                    socket.set_nodelay(true)?;
                    socket.set_write_timeout(Some(Duration::from_millis(400)))?;
                    return Ok((
                        socket.try_clone()?,
                        socket,
                        first,
                        log.contains("FLINT_LAB_LUCI"),
                        log.contains("FLINT_LAB_FW_OK"),
                    ));
                }
            }
        })();
        let (mut reader, panel, first, extra_luci, fw_ok) = match connected {
            Ok(result) => result,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let frame = Arc::new(Mutex::new((1, first)));
        let latest = frame.clone();
        thread::spawn(move || {
            let mut buf = vec![0; FRAME];
            while reader.read_exact(&mut buf).is_ok() {
                let mut state = latest.lock().unwrap();
                state.0 += 1;
                std::mem::swap(&mut state.1, &mut buf);
            }
            latest.lock().unwrap().0 = 0;
        });
        Ok(Self {
            child,
            _dir: dir,
            luci,
            extra_luci,
            fw_ok,
            frame,
            panel,
        })
    }

    pub fn touch(&mut self, data: &[u8]) -> Result<()> {
        ensure!(
            data.len() == 5
                && u16::from_be_bytes([data[0], data[1]]) < 320
                && data[2] == 0
                && data[3] < 240
                && data[4] <= 1,
            "Invalid touch point"
        );
        self.panel.write_all(data)?;
        Ok(())
    }
}
