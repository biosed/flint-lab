use crate::bench::{self, Action, Form, Kind, State};
use crate::ui::{INK, MINT, MUTED, WHITE, action, label};
use anyhow::Result;
use eframe::egui::*;
use std::thread::{self, JoinHandle};

#[derive(Default)]
pub struct Desk {
    state: State,
    job: Option<JoinHandle<Result<State>>>,
    form: Option<Form>,
    error: Option<String>,
    message: String,
    preview: String,
    demo: bool,
    samples: bool,
    port: u16,
}
impl Desk {
    pub fn connected(port: u16, demo: bool) -> Self {
        let mut desk = Self {
            port,
            demo,
            ..Self::default()
        };
        desk.request(Action::Refresh);
        desk
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn request(&mut self, action: Action) {
        if self.busy() {
            return;
        }
        self.error = None;
        self.message = match &action {
            Action::Refresh => "Reading guest settings…",
            Action::Check => "Testing firewall and local peers…",
            Action::Create(_) => "Applying settings inside the VM…",
            Action::Switch(..) => "Waiting for the interface…",
            Action::Preview => "Reading applied settings…",
        }
        .into();
        let demo = self.demo && !(self.samples && matches!(action, Action::Preview));
        let port = self.port;
        self.job = Some(thread::spawn(move || bench::run(port, action, demo)));
    }
    pub fn update(&mut self, ctx: &Context) {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            let result = self
                .job
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Session worker stopped")));
            self.message.clear();
            match result {
                Err(e) => self.error = Some(format!("{e:#}")),
                Ok(state) => {
                    if let Some(p) = &state.preview {
                        self.preview = p.preview();
                    }
                    self.form = None;
                    self.state = state;
                }
            }
        }
        if self.form.is_some() {
            self.editor(ctx)
        }
        if self.state.preview.is_some() {
            self.export(ctx)
        }
    }
    fn editor(&mut self, ctx: &Context) {
        let mut open = true;
        let mut submit = None;
        let busy = self.busy();
        let f = self.form.as_mut().unwrap();
        let lan = f.kind == Kind::Lan;
        Window::new(if lan{"New network"}else{"New WireGuard interface"})
            .open(&mut open).collapsible(false).resizable(false).default_width(430.)
            .anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{
            ui.set_width(420.);
            ui.add_enabled_ui(!busy,|ui|{
                field(ui,"Interface name",&mut f.name,if lan{"studio"}else{"wg_studio"});
                field(ui,"IPv4 address / prefix",&mut f.address,if lan{"192.168.53.1/24"}else{"10.9.0.2/32"});
                if lan{
                    field(ui,"2.4 GHz SSID (optional)",&mut f.ssid,"Studio");
                    ui.label(label("Creates an isolated /24 bridge and a DHCP pool from .100 to .199. DNS and DHCP are allowed. Wi-Fi uses a test password."));
                }else{
                    ui.label(label("The guest generates a temporary private key. Leave peer details empty for a standalone interface."));
                    field(ui,"Peer public key",&mut f.peer,"Base64 public key");
                    ui.columns(2,|cols|{
                        field(&mut cols[0],"Endpoint host",&mut f.endpoint,"vpn.example.org");
                        field(&mut cols[1],"UDP port",&mut f.port,"51820");
                    });
                    field(ui,"Allowed IPs",&mut f.allowed,"10.9.0.0/24, fd00::/64");
                    ComboBox::from_label("Route LAN via tunnel (IPv4)").selected_text(if f.source.is_empty(){"None"}else{&f.source}).show_ui(ui,|ui|{
                        ui.selectable_value(&mut f.source,String::new(),"None");
                        for name in &self.state.sources {ui.selectable_value(&mut f.source,name.clone(),name);}
                    });
                    ui.label(label("Create a network first to pair it. Pairing adds a dedicated routing table, forwarding and NAT. Include 0.0.0.0/0 in Allowed IPs. Starts down and offline."));
                }
                if let Some(err)=&self.error{ui.colored_label(Color32::LIGHT_RED,err);}
                ui.add_space(6.);
                if action(ui,"Create in VM",true){
                    match f.validate(){
                        Ok(())=>submit=Some(f.clone()),Err(e)=>self.error=Some(e.to_string())
                    }
                }
            });
        });
        if !open {
            self.form = None;
            self.error = None;
        }
        if let Some(form) = submit {
            self.request(Action::Create(form));
        }
    }
    fn export(&mut self, ctx: &Context) {
        let mut open = true;
        let mut saved = false;
        Window::new("Export configuration").open(&mut open).default_width(630.).collapsible(false)
        .anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{
            ui.label("Snapshot of applied settings. Use Save & Apply in LuCI before opening this preview.");
            ui.label(label("Private keys, passwords and VM management settings are omitted. SSIDs, public keys and endpoints remain. Review before sharing."));
            ui.colored_label(Color32::LIGHT_YELLOW,"For reloading in Flint Lab or manual migration. Do not restore directly to a router.");
            if self.demo && !self.samples {ui.label(label("Sample IoT, Wi-Fi and WireGuard entries are excluded. The LAN baseline is included."));}
            ScrollArea::both().max_height(310.).show(ui,|ui|{
                ui.add(TextEdit::multiline(&mut self.preview.as_str()).font(TextStyle::Monospace).desired_width(580.));
            });
            if let Some(e)=&self.error{ui.colored_label(Color32::LIGHT_RED,e);}
            if action(ui,"Save configuration archive",true) && let Some(path)=rfd::FileDialog::new().set_file_name("flint-lab-config.tar.gz").save_file(){
                match self.state.preview.as_ref().unwrap().export(&path){
                    Ok(())=>{self.message="Configuration saved".into();self.error=None;saved=true;},
                    Err(e)=>self.error=Some(format!("{e:#}"))
                }
            }
        });
        if !open || saved {
            self.state.preview = None;
            self.preview.clear();
        }
    }
    pub fn show(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Networks").size(21.).strong().color(WHITE));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.busy() && self.form.is_none() && self.state.preview.is_none(),
                        Button::new("Refresh"),
                    )
                    .clicked()
                {
                    self.request(Action::Refresh);
                }
            });
        });
        ui.add_space(5.);
        let s = &self.state;
        ui.label(label(&format!(
            "{} Wi-Fi   /   {} DHCP   /   {} peers   /   {} rules",
            s.wifi, s.pools, s.peers, s.rules
        )));
        ui.add_space(6.);
        let mut command = None;
        let active = !self.busy() && self.form.is_none() && self.state.preview.is_none();
        let list_h = (ui.available_height() - 308.).max(142.);
        ScrollArea::vertical()
            .id_salt("network_rows")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if s.rows.is_empty() {
                    ui.label(label("No guest interfaces loaded"));
                }
                for r in &s.rows {
                    Frame::new()
                        .fill(INK)
                        .corner_radius(8)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(9., 9.), Sense::hover());
                                ui.painter().circle_filled(
                                    rect.center(),
                                    4.,
                                    if r.up { MINT } else { MUTED },
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&r.name).strong().color(WHITE).size(15.),
                                    );
                                    let hint = if r.ip.is_empty() {
                                        if r.up { "Up" } else { "Down" }
                                    } else {
                                        &r.ip
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{}   ·   {hint}",
                                            if r.proto == "wireguard" {
                                                "WireGuard"
                                            } else {
                                                &r.proto
                                            }
                                        ))
                                        .size(13.)
                                        .color(MUTED),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add_enabled(
                                            active && r.device != "eth0",
                                            Button::new(if r.up { "Stop" } else { "Start" })
                                                .min_size(vec2(54., 28.)),
                                        )
                                        .clicked()
                                    {
                                        command = Some(Action::Switch(r.name.clone(), !r.up));
                                    }
                                });
                            });
                        });
                }
            });
        ui.add_space(4.);
        ui.add_enabled_ui(active, |ui| {
            ui.columns(2, |cols| {
                if action(&mut cols[0], "+ Network", false) {
                    self.error = None;
                    self.form = Some(Form::default());
                }
                if action(&mut cols[1], "+ WireGuard", false) {
                    self.error = None;
                    self.form = Some(Form {
                        kind: Kind::WireGuard,
                        port: "51820".into(),
                        ..Default::default()
                    });
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Guest checks")
                        .size(16.)
                        .strong()
                        .color(WHITE),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Run checks").clicked() {
                        command = Some(Action::Check);
                    }
                });
            });
            for (name, result) in [
                ("Firewall syntax", s.checks.map(|r| r.0)),
                ("WireGuard loopback", s.checks.map(|r| r.1)),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label(name));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, color) = match result {
                            Some(true) => ("Passed", MINT),
                            Some(false) => ("Failed", Color32::LIGHT_RED),
                            None => ("Not run", MUTED),
                        };
                        ui.colored_label(color, text);
                    });
                });
            }
            ui.add_space(4.);
            if self.demo {
                ui.checkbox(&mut self.samples, "Include sample networks in export");
            }
            if action(ui, "Preview & export", true) {
                command = Some(Action::Preview);
            }
        });
        if let Some(a) = command {
            self.request(a);
        }
        if let Some(e) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, e);
        } else if !self.message.is_empty() {
            ui.label(RichText::new(&self.message).color(MINT));
        } else {
            ui.label(label(
                "Apply edits in LuCI, then refresh. External endpoints stay offline.",
            ));
        }
    }
}
fn field(ui: &mut Ui, title: &str, text: &mut String, hint: &str) {
    ui.label(RichText::new(title).color(WHITE));
    ui.add(
        TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .char_limit(512),
    );
}
