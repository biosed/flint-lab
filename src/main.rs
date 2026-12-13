mod config;
mod machine;
mod ui;
use anyhow::{Result, ensure};
use machine::Machine;
use std::{
    path::PathBuf,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

fn swipe(vm: &mut Machine, left: bool) -> Result<()> {
    for step in 0..=8 {
        let x = if left {
            280 - step * 30
        } else {
            40 + step * 30
        };
        vm.touch(&[(x >> 8) as u8, x as u8, 0, 120, 1])?;
    }
    vm.touch(&[0, 160, 0, 120, 0])
}

fn smoke(file: PathBuf, backup: Option<std::ffi::OsString>) -> Result<()> {
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };
    let now = Instant::now();
    let profile = backup
        .as_deref()
        .map(|p| config::Profile::load(p.as_ref()))
        .transpose()?;
    if let Some(profile) = &profile {
        println!("{}", profile.summary());
    }
    let mut vm = Machine::boot(&file, profile.as_ref(), &AtomicBool::new(false))?;
    println!(
        "Booted in {:.1}s, extra LuCI = {}",
        now.elapsed().as_secs_f32(),
        vm.extra_luci
    );
    let mut client = TcpStream::connect(("127.0.0.1", vm.luci))?;
    client.set_read_timeout(Some(Duration::from_secs(12)))?;
    write!(
        client,
        "GET /cgi-bin/luci/ HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        vm.luci
    )?;
    let mut response = Vec::new();
    client.take(1024 * 1024).read_to_end(&mut response)?;
    let http = String::from_utf8_lossy(&response);
    ensure!(
        (http.lines().next().unwrap_or("").contains("200")
            || http.contains("x-luci-login-required: yes"))
            && http.contains("Flint-Lab"),
        "LuCI unavailable: {}",
        http.chars().take(400).collect::<String>()
    );
    println!("LuCI login page OK, fw4 check = {}", vm.fw_ok);
    vm.touch(&[0, 160, 0, 120, 1])?;
    vm.touch(&[0, 160, 0, 120, 0])?;
    thread::sleep(Duration::from_secs(2));
    let before = vm.frame.lock().unwrap().1.clone();
    swipe(&mut vm, true)?;
    for _ in 0..60 {
        thread::sleep(Duration::from_millis(100));
        let frame = vm.frame.lock().unwrap();
        if frame.0 > 1 && frame.1.iter().zip(&before).filter(|(a, b)| a != b).count() > 5000 {
            println!("Panel responded to swipe (frame {})", frame.0);
            return Ok(());
        }
    }
    anyhow::bail!("No substantial panel change after swipe")
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    match args.next().and_then(|a| a.into_string().ok()).as_deref() {
        Some("--smoke") => smoke(
            machine::import(&PathBuf::from(
                args.next().ok_or_else(|| anyhow::anyhow!("Missing .bin"))?,
            ))?,
            args.next(),
        ),
        Some("--smoke-latest") => smoke(
            machine::store(&machine::download()?, "snapshot")?,
            args.next(),
        ),
        Some("--config") => ui::run(args.next().map(PathBuf::from)),
        _ => ui::run(None),
    }
}
