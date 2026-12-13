use crate::{
    machine::{self, Machine},
    swipe,
};
use anyhow::{Context, Result};
use eframe::egui::{self, *};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(crate) const MINT: Color32 = Color32::from_rgb(89, 224, 191);
pub(crate) const INK: Color32 = Color32::from_rgb(14, 23, 35);
const PANEL: Color32 = Color32::from_rgb(23, 36, 51);
pub(crate) const MUTED: Color32 = Color32::from_rgb(160, 181, 201);
pub(crate) const WHITE: Color32 = Color32::from_rgb(236, 245, 249);
enum Outcome {
    Saved(PathBuf),
    Running(Machine),
}

struct Lab {
    desk: crate::desk::Desk,
    profile: Option<crate::config::Profile>,
    report: bool,
    images: Vec<PathBuf>,
    selected: Option<PathBuf>,
    job: Option<JoinHandle<Result<Outcome>>>,
    booting: bool,
    cancel: Arc<AtomicBool>,
    vm: Option<Machine>,
    frame: u64,
    screen: Option<TextureHandle>,
    pointer: Option<(u16, u8)>,
    moved: Instant,
    error: Option<String>,
    logo: TextureHandle,
}
impl Drop for Lab {
    fn drop(&mut self) {
        if self.booting {
            self.cancel.store(true, Ordering::Relaxed);
            if let Some(job) = self.job.take() {
                let _ = job.join();
            }
        }
    }
}

pub(crate) fn label(t: &str) -> RichText {
    RichText::new(t).size(14.).color(MUTED)
}
pub(crate) fn action(ui: &mut Ui, name: &str, active: bool) -> bool {
    let mut button = Button::new(
        RichText::new(name)
            .color(if active { INK } else { WHITE })
            .size(15.)
            .strong(),
    )
    .corner_radius(8);
    if active {
        button = button.fill(MINT);
    }
    ui.add_sized([ui.available_width(), 39.], button).clicked()
}

impl Lab {
    fn reload(&mut self, chosen: Option<PathBuf>) -> Result<()> {
        self.images = std::fs::read_dir(machine::library()?)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|s| s == "bin") && p.is_file())
            .collect();
        self.images
            .sort_by_key(|path| std::cmp::Reverse(path.metadata().and_then(|m| m.modified()).ok()));
        self.images.retain(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            !name.starts_with("local-")
                || !p
                    .with_file_name(name.replacen("local-", "snapshot-", 1))
                    .is_file()
        });
        self.selected = chosen.or_else(|| self.images.first().cloned());
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        if self.job.as_ref().is_some_and(|job| job.is_finished()) {
            let result = self.job.take().unwrap().join();
            self.booting = false;
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            match result.map_err(|_| anyhow::anyhow!("Worker stopped unexpectedly"))?? {
                Outcome::Saved(path) => self.reload(Some(path))?,
                Outcome::Running(vm) => {
                    self.desk = crate::desk::Desk::connected(vm.luci, self.profile.is_none());
                    self.vm = Some(vm);
                }
            }
        }
        Ok(())
    }
    fn stop(&mut self) {
        self.desk = Default::default();
        self.vm = None;
        self.frame = 0;
        self.pointer = None;
        self.screen = None;
    }
    fn start(
        &mut self,
        boot: bool,
        f: impl FnOnce(Arc<AtomicBool>) -> Result<Outcome> + Send + 'static,
    ) {
        self.cancel = Arc::default();
        self.error = None;
        self.booting = boot;
        let cancel = self.cancel.clone();
        self.job = Some(thread::spawn(move || f(cancel)));
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.image((self.logo.id(), vec2(42., 42.)));
            ui.label(RichText::new("Flint Lab").size(25.).strong().color(WHITE));
        });
        ui.add_space(4.);
        ui.label(label("GL-BE14000    /    OpenWrt"));
        ui.add_space(10.);
        ui.label(RichText::new("Firmware").size(18.).strong().color(WHITE));
        ui.add_space(6.);
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            if self.images.is_empty() {
                ui.label(label(
                    "Download a snapshot or import a panel-enabled sysupgrade image.",
                ));
            }
            ScrollArea::vertical()
                .max_height((ui.available_height() - 386.).max(60.))
                .show(ui, |ui| {
                    for path in &self.images {
                        if self.vm.is_some() && self.selected.as_ref() != Some(path) {
                            continue;
                        }
                        let name = path.file_stem().unwrap().to_string_lossy();
                        let (kind, id) = name.split_once('-').unwrap_or(("local", &name));
                        let title = if kind == "snapshot" {
                            "OpenWrt snapshot"
                        } else {
                            "Local image"
                        };
                        let size = path
                            .metadata()
                            .map(|m| m.len() as f32 / 1048576.)
                            .unwrap_or_default();
                        let selected = self.selected.as_ref() == Some(path);
                        let text = RichText::new(format!(
                            "{title}\n{}   ·   {size:.1} MiB",
                            id.chars().take(10).collect::<String>()
                        ))
                        .size(15.)
                        .color(if selected { MINT } else { WHITE });
                        let btn = Button::new(text)
                            .fill(if selected {
                                Color32::from_rgb(23, 66, 69)
                            } else {
                                INK
                            })
                            .corner_radius(8);
                        if ui
                            .add_sized([ui.available_width(), 57.], btn)
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            self.selected = Some(path.clone());
                            self.error = None;
                        }
                    }
                });
            ui.add_space(6.);
            if self.vm.is_some() {
                return;
            }
            if action(ui, "Download latest", self.images.is_empty()) {
                self.start(false, |_| {
                    Ok(Outcome::Saved(machine::store(
                        &machine::download()?,
                        "snapshot",
                    )?))
                });
            }
            if action(ui, "Import .bin", false)
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("OpenWrt", &["bin"])
                    .pick_file()
            {
                self.start(false, move |_| Ok(Outcome::Saved(machine::import(&path)?)));
            }
            if self.profile.is_some() {
                if action(ui, "Remove configuration", false) {
                    self.profile = None;
                }
            } else if action(ui, "Load backup", false)
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("OpenWrt backup", &["gz", "tgz"])
                    .pick_file()
            {
                match crate::config::Profile::load(&path) {
                    Ok(p) => {
                        self.profile = Some(p);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
        });
        ui.add_space(4.);
        ui.separator();
        ui.add_space(8.);
        if let Some(vm) = &self.vm {
            ui.label(
                RichText::new("OpenWrt settings")
                    .size(18.)
                    .strong()
                    .color(WHITE),
            );
            for (title, route) in [
                ("Open LuCI", ""),
                ("Interfaces", "admin/network/network"),
                ("Firewall", "admin/network/firewall"),
                ("DHCP and DNS", "admin/network/dhcp"),
            ] {
                if action(ui, title, route.is_empty())
                    && let Err(e) = webbrowser::open(&format!(
                        "http://127.0.0.1:{}/cgi-bin/luci/{route}",
                        vm.luci
                    ))
                {
                    self.error = Some(e.to_string());
                }
            }
            ui.label(label(
                "Use root with a blank password. Save & Apply before exporting.",
            ));
            ui.add_space(12.);
            ui.separator();
            ui.add_enabled_ui(!self.desk.busy(), |ui| {
                if action(ui, "Stop session", false) {
                    self.stop();
                }
            });
        } else if self.booting {
            if action(ui, "Cancel boot", false) {
                self.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            ui.add_enabled_ui(self.selected.is_some() && self.job.is_none(), |ui| {
                if action(ui, "Start session", true)
                    && let Some(path) = self.selected.clone()
                {
                    let profile = self.profile.clone();
                    self.start(true, move |cancel| {
                        Ok(Outcome::Running(Machine::boot(
                            &path,
                            profile.as_ref(),
                            &cancel,
                        )?))
                    });
                }
            });
        }
        ui.add_space(8.);
        if let Some(p) = &self.profile {
            ui.label(RichText::new(p.summary()).size(13.).color(MUTED));
            if ui
                .link(RichText::new("View import report").color(MINT))
                .clicked()
            {
                self.report = true;
            }
        } else {
            ui.label(label("Demo settings. Stopping resets the VM."));
        }
    }

    fn panel(&mut self, ui: &mut Ui, ctx: &egui::Context) -> Result<()> {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Touchscreen").size(22.).strong().color(WHITE));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if self.vm.is_some() {
                        "Running"
                    } else if self.job.is_some() {
                        "Preparing"
                    } else {
                        "Offline"
                    })
                    .color(MINT)
                    .size(14.),
                );
            });
        });
        ui.add_space(16.);
        let width = ui
            .available_width()
            .min((ui.available_height() - 82.).max(170.) * 4. / 3.)
            .min(820.);
        let size = vec2(width, width * 0.75);
        ui.vertical_centered(|ui| -> Result<()> {
            if let Some(vm) = &mut self.vm {
                let frame = vm.frame.lock().unwrap();
                anyhow::ensure!(frame.0 != 0, "Display disconnected. Restart the session.");
                if frame.0 != self.frame {
                    let mut rgb = Vec::with_capacity(320 * 240 * 3);
                    for pair in frame.1.chunks_exact(2) {
                        let c = u16::from_le_bytes([pair[0], pair[1]]);
                        rgb.extend_from_slice(&[
                            ((c >> 11) * 255 / 31) as u8,
                            (((c >> 5) & 63) * 255 / 63) as u8,
                            ((c & 31) * 255 / 31) as u8,
                        ]);
                    }
                    let data = ColorImage::from_rgb([320, 240], &rgb);
                    if let Some(tex) = self.screen.as_mut() {
                        tex.set(data, TextureOptions::LINEAR)
                    } else {
                        self.screen = Some(ctx.load_texture("panel", data, TextureOptions::LINEAR));
                    }
                    self.frame = frame.0;
                }
                drop(frame);
                let response = ui
                    .add(
                        egui::Image::new((self.screen.as_ref().unwrap().id(), size))
                            .sense(Sense::click_and_drag()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let (pos, start, down) = ctx.input(|i| {
                    (
                        i.pointer.interact_pos(),
                        i.pointer.primary_pressed(),
                        i.pointer.primary_down() && i.focused,
                    )
                });
                if let Some(pos) = pos
                    && ((start && response.hovered())
                        || (self.pointer.is_some()
                            && self.moved.elapsed() >= Duration::from_millis(32)))
                {
                    let rel = pos - response.rect.min;
                    let x = (rel.x * 320. / size.x).clamp(0., 319.) as u16;
                    let y = (rel.y * 240. / size.y).clamp(0., 239.) as u8;
                    if self.pointer != Some((x, y)) {
                        vm.touch(&[(x >> 8) as u8, x as u8, 0, y, 1])?;
                        self.pointer = Some((x, y));
                        self.moved = Instant::now();
                    }
                }
                if !down && let Some((x, y)) = self.pointer.take() {
                    vm.touch(&[(x >> 8) as u8, x as u8, 0, y, 0])?;
                }
                ui.add_space(8.);
                ui.horizontal(|ui| -> Result<()> {
                    ui.add_space((ui.available_width() / 2. - 125.).max(0.));
                    if ui.add_sized([120., 32.], Button::new("Previous")).clicked() {
                        swipe(vm, false)?
                    }
                    if ui.add_sized([120., 32.], Button::new("Next")).clicked() {
                        swipe(vm, true)?
                    }
                    Ok(())
                })
                .inner?;
            } else {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(rect, 14, PANEL);
                let text = if self.booting {
                    "Starting OpenWrt…"
                } else if self.job.is_some() {
                    "Preparing firmware…"
                } else if self.images.is_empty() {
                    "Choose firmware to begin"
                } else {
                    "Ready to start"
                };
                ui.painter().text(
                    rect.center() - vec2(0., 16.),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(22.),
                    WHITE,
                );
                let tip = if self.booting {
                    "Software emulation can take a few minutes."
                } else {
                    "320 × 240   /   Virtual display"
                };
                ui.painter().text(
                    rect.center() + vec2(0., 18.),
                    Align2::CENTER_CENTER,
                    tip,
                    FontId::proportional(14.),
                    MUTED,
                );
            }
            Ok(())
        })
        .inner?;
        Ok(())
    }
}
impl eframe::App for Lab {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Err(e) = self.finish() {
            self.error = Some(format!("{e:#}"));
        }
        SidePanel::left("library")
            .resizable(false)
            .exact_width(272.)
            .frame(Frame::new().fill(PANEL).inner_margin(20))
            .show(ctx, |ui| self.sidebar(ui));
        if self.vm.is_some() {
            SidePanel::right("network")
                .resizable(false)
                .exact_width(350.)
                .frame(Frame::new().fill(PANEL).inner_margin(18))
                .show(ctx, |ui| self.desk.show(ui));
        }
        TopBottomPanel::bottom("status")
            .frame(Frame::new().fill(INK).inner_margin(10))
            .show(ctx, |ui| {
                if let Some(e) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, e);
                } else if let Some(vm) = &self.vm {
                    ui.label(if vm.fw_ok {
                        RichText::new("Firewall syntax passed at boot").color(MINT)
                    } else {
                        RichText::new("Firewall check failed or unavailable")
                            .color(Color32::LIGHT_RED)
                    });
                    ui.label(label(if vm.extra_luci {
                        "LuCI added for this session   ·   Tap or drag to interact"
                    } else {
                        "Tap or drag to interact   ·   Firmware LuCI"
                    }));
                } else {
                    ui.label(label("Disposable ARM64 VM   ·   Local connections only"));
                }
            });
        CentralPanel::default()
            .frame(Frame::new().fill(INK).inner_margin(24))
            .show(ctx, |ui| {
                if let Err(e) = self.panel(ui, ctx) {
                    self.stop();
                    self.error = Some(e.to_string());
                }
            });
        if self.vm.is_some() {
            self.desk.update(ctx);
        }
        if let Some(profile) = &self.profile {
            Window::new("Import report").open(&mut self.report).default_width(430.).resizable(false).show(ctx,|ui|{
                ui.label(profile.summary());
                ui.separator();
                ui.label("The lab reads network, wireless, dhcp and firewall. It keeps selected settings and replaces loopback. A separate interface provides access to LuCI.");
                ui.label("Wi-Fi passwords are placeholders. Public peer settings are retained. Private keys, scripts and physical port assignments stay out of the VM.");
                ui.add_space(6.);
                ui.strong("Skipped sections in these four files");
                ScrollArea::vertical().max_height(240.).show(ui,|ui|{
                    for (kind,count) in profile.reasons(){ui.label(format!("{count}    {kind}"));}
                });
                ui.separator();
                ui.label("Changes are temporary. Stop the session to reset.");
            });
        }
        if self.job.is_some() || self.vm.is_some() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
}
pub fn run(backup: Option<PathBuf>) -> Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/flint-lab.png"))
        .context("App icon")?;
    let logo = ColorImage::from_rgba_unmultiplied([128, 128], &icon.rgba);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_app_id("flint-lab")
            .with_inner_size([1240., 760.])
            .with_min_inner_size([1040., 680.])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "Flint Lab",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(Visuals::dark());
            cc.egui_ctx.style_mut(|s| {
                s.spacing.item_spacing = vec2(10., 8.);
                s.visuals.widgets.inactive.bg_fill = Color32::from_rgb(42, 59, 78);
                s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(42, 59, 78);
            });
            let mut lab = Lab {
                desk: Default::default(),
                profile: None,
                report: false,
                images: vec![],
                selected: None,
                job: None,
                booting: false,
                cancel: Arc::default(),
                vm: None,
                frame: 0,
                screen: None,
                pointer: None,
                moved: Instant::now(),
                error: None,
                logo: cc
                    .egui_ctx
                    .load_texture("logo", logo, TextureOptions::LINEAR),
            };
            if let Err(e) = lab.reload(None) {
                lab.error = Some(e.to_string());
            }
            if let Some(path) = backup {
                match crate::config::Profile::load(&path) {
                    Ok(p) => lab.profile = Some(p),
                    Err(e) => lab.error = Some(e.to_string()),
                }
            }
            if std::env::args_os().any(|a| a == "--start")
                && lab.error.is_none()
                && let Some(path) = lab.selected.clone()
            {
                let profile = lab.profile.clone();
                lab.start(true, move |cancel| {
                    Ok(Outcome::Running(Machine::boot(
                        &path,
                        profile.as_ref(),
                        &cancel,
                    )?))
                });
            }
            Ok(Box::new(lab))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
