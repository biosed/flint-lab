//! Explicit operations against this process's loopback-only VM.
use crate::config::{Profile, valid_public_key};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::Ipv4Addr, thread, time::Duration};

struct Client {
    agent: ureq::Agent,
    url: String,
    sid: String,
}
impl Client {
    fn connect(port: u16) -> Result<Self> {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .new_agent();
        let mut c = Self {
            agent,
            url: format!("http://127.0.0.1:{port}/ubus"),
            sid: "0".repeat(32),
        };
        let session = c
            .call("session", "login", json!({"username":"root","password":""}))
            .context("The testbed needs a guest with the default empty OpenWrt password")?;
        c.sid = session["ubus_rpc_session"]
            .as_str()
            .context("No VM session")?
            .to_owned();
        Ok(c)
    }
    fn call(&self, object: &str, method: &str, args: Value) -> Result<Value> {
        let body =
            json!({"jsonrpc":"2.0","id":1,"method":"call","params":[self.sid,object,method,args]});
        let mut response = self.agent.post(&self.url).send_json(&body)?;
        ensure!(response.status().is_success(), "Unexpected guest response");
        let value: Value = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_json()?;
        ensure!(
            value["result"][0] == 0,
            "Guest rejected {object}.{method}. Check that the v0.3 guest is installed."
        );
        Ok(value["result"][1].clone())
    }
    fn read(&self) -> Result<BTreeMap<String, Value>> {
        let mut files = BTreeMap::new();
        for key in ["network", "wireless", "dhcp", "firewall"] {
            let reply = self.call("uci", "get", json!({"config":key}))?;
            ensure!(reply["values"].is_object(), "Missing {key} configuration");
            files.insert(key.to_owned(), reply["values"].clone());
        }
        Ok(files)
    }
    fn add(&self, config: &str, kind: &str, id: &str, values: Value) -> Result<()> {
        self.call(
            "uci",
            "add",
            json!({"config":config,"type":kind,"name":id,"values":values}),
        )?;
        Ok(())
    }
    fn apply(&self) -> Result<()> {
        self.call("uci", "apply", json!({"rollback":false}))?;
        thread::sleep(Duration::from_millis(1200));
        Ok(())
    }
    fn toggle(&self, id: &str, up: bool) -> Result<()> {
        let command = if up { "/sbin/ifup" } else { "/sbin/ifdown" };
        let res = self.call("file", "exec", json!({"command":command,"params":[id]}))?;
        ensure!(res["code"] == 0, "Guest could not switch {id}");
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(300));
            if self
                .interfaces()?
                .iter()
                .any(|r| r.name == id && r.up == up)
            {
                return Ok(());
            }
        }
        bail!("Interface {id} has not reached the requested state. Refresh or check LuCI.")
    }
    fn interfaces(&self) -> Result<Vec<Interface>> {
        let reply = self.call("network.interface", "dump", json!({}))?;
        let mut rows = Vec::new();
        for r in reply["interface"]
            .as_array()
            .context("Missing interface list")?
        {
            let name = r["interface"].as_str().context("Invalid interface")?;
            if !usable(name) {
                continue;
            }
            let addr = &r["ipv4-address"][0];
            rows.push(Interface {
                name: name.to_owned(),
                proto: r["proto"].as_str().unwrap_or("none").to_owned(),
                up: r["up"] == true,
                ip: addr["address"]
                    .as_str()
                    .map(|ip| format!("{ip}/{}", addr["mask"]))
                    .unwrap_or_default(),
                device: r["device"].as_str().unwrap_or("").to_string(),
            });
        }
        Ok(rows)
    }
}

fn usable(name: &str) -> bool {
    !matches!(name, "" | "labmgmt" | "loopback" | "fltest0" | "fltest1")
        && name.len() <= 31
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub struct Interface {
    pub name: String,
    pub proto: String,
    pub ip: String,
    pub up: bool,
    pub device: String,
}
#[derive(Clone, PartialEq, Default)]
pub enum Kind {
    #[default]
    Lan,
    WireGuard,
}
#[derive(Default, Clone)]
pub struct Form {
    pub kind: Kind,
    pub name: String,
    pub address: String,
    pub ssid: String,
    pub peer: String,
    pub endpoint: String,
    pub port: String,
    pub allowed: String,
    pub source: String,
}
impl Form {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            usable(&self.name)
                && self.name.len() <= 12
                && !matches!(
                    self.name.as_str(),
                    "wg_demo"
                        | "wg_test"
                        | "iot"
                        | "lan"
                        | "wan"
                        | "eth0"
                        | "lo"
                        | "home"
                        | "iot2g"
                        | "iot_bridge"
                        | "iot_dhcp"
                        | "iot_dns"
                ),
            "Choose a unique interface name with 1–12 letters, numbers or underscores"
        );
        let (ip, prefix) = self
            .address
            .split_once('/')
            .context("Enter an IPv4 address with prefix, such as 192.168.30.1/24")?;
        let ip = ip.parse::<Ipv4Addr>()?;
        let prefix = prefix.parse::<u8>()?;
        ensure!(
            prefix > 0
                && prefix <= 32
                && !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && ip.octets()[..3] != [10, 0, 2],
            "Invalid address or reserved management subnet"
        );
        if self.kind == Kind::Lan {
            ensure!(
                prefix == 24 && (1..=99).contains(&ip.octets()[3]),
                "Use a /24 with the router at .1 to .99, outside the DHCP pool"
            );
            ensure!(
                self.ssid.len() <= 32 && !self.ssid.chars().any(char::is_control),
                "SSID must fit in 32 bytes"
            );
        } else if !self.peer.is_empty() || !self.endpoint.is_empty() || !self.allowed.is_empty() {
            ensure!(
                valid_public_key(&self.peer),
                "Enter a WireGuard peer public key (32 bytes in Base64)"
            );
            ensure!(
                self.endpoint.len() <= 253
                    && !self.endpoint.is_empty()
                    && self
                        .endpoint
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
                    && self.port.parse::<u16>().is_ok_and(|p| p > 0),
                "Check the endpoint host and UDP port"
            );
            for net in self.allowed.split(',') {
                let (addr, bits) = net
                    .trim()
                    .split_once('/')
                    .context("Enter comma-separated Allowed IPs with prefixes")?;
                let addr = addr.parse::<std::net::IpAddr>()?;
                ensure!(
                    bits.parse::<u8>()? <= if addr.is_ipv4() { 32 } else { 128 },
                    "Invalid Allowed IP prefix"
                );
            }
        }
        Ok(())
    }
    fn install(&self, c: &Client) -> Result<()> {
        self.validate()?;
        let rows = c.read()?;
        let name = &self.name;
        let bridge = format!("br-{name}");
        let peer_id = format!("{name}_peer");
        let device_id = format!("{name}_dev");
        let ids = ["53", "67", "out", "route", "rule"].map(|suffix| format!("{name}_{suffix}"));
        for file in rows.values() {
            for (id, s) in file.as_object().unwrap() {
                ensure!(
                    id != name
                        && !ids.contains(id)
                        && id != &device_id
                        && id != &peer_id
                        && s["name"] != bridge
                        && s["name"] != *name
                        && s["device"] != *name
                        && s["interface"] != *name,
                    "An interface, device or zone already uses this name"
                );
            }
        }
        let ip = self.address.split('/').next().unwrap();
        let new_ip = ip.parse::<Ipv4Addr>()?;
        for s in rows["network"].as_object().unwrap().values() {
            for old in ["ipaddr", "addresses"]
                .iter()
                .flat_map(|field| values(&s[*field]))
            {
                if let Ok(existing) = old.split('/').next().unwrap().parse::<Ipv4Addr>() {
                    ensure!(
                        existing != new_ip
                            && (self.kind != Kind::Lan
                                || existing.octets()[..3] != new_ip.octets()[..3]),
                        "This address or LAN subnet is already in use"
                    );
                }
            }
        }
        if self.kind == Kind::Lan {
            let radio = rows["wireless"]
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, s)| s[".type"] == "wifi-device" && s["band"] == "2g")
                .map(|(id, _)| id);
            ensure!(
                self.ssid.is_empty() || radio.is_some(),
                "No 2.4 GHz radio definition. Leave SSID empty or edit wireless in LuCI."
            );
            c.add(
                "network",
                "device",
                &device_id,
                json!({"name":bridge,"type":"bridge","bridge_empty":"1"}),
            )?;
            c.add(
                "network",
                "interface",
                name,
                json!({"proto":"static","device":bridge,"ipaddr":ip,"netmask":"255.255.255.0"}),
            )?;
            c.add(
                "dhcp",
                "dhcp",
                name,
                json!({"interface":name,"start":"100","limit":"100","leasetime":"12h"}),
            )?;
            c.add("firewall","zone",name,json!({"name":name,"network":[name],"input":"REJECT","output":"ACCEPT","forward":"REJECT"}))?;
            for (port, proto) in [("53", "tcp udp"), ("67", "udp")] {
                c.add(
                    "firewall",
                    "rule",
                    &format!("{name}_{port}"),
                    json!({"src":name,"dest_port":port,"proto":proto,"target":"ACCEPT"}),
                )?;
            }
            if !self.ssid.is_empty() {
                c.add("wireless","wifi-iface",name,json!({"device":radio,"mode":"ap","network":name,"ssid":self.ssid,"encryption":"psk2+ccmp","key":"lab-only-placeholder","isolate":"1"}))?;
            }
        } else {
            if !self.source.is_empty() {
                let source = &self.source;
                ensure!(
                    lan_sources(&rows).contains(source),
                    "Select an unpaired LAN with its own firewall zone"
                );
                ensure!(
                    self.allowed.split(',').any(|a| a.trim() == "0.0.0.0/0"),
                    "Include 0.0.0.0/0 in Allowed IPs to pair this LAN"
                );
                let table = (2000..3000)
                    .map(|id| id.to_string())
                    .find(|id| {
                        rows["network"]
                            .as_object()
                            .unwrap()
                            .values()
                            .all(|section| {
                                ["priority", "lookup", "ip4table", "table"]
                                    .iter()
                                    .all(|f| section[*f] != **id)
                            })
                    })
                    .context("No free IPv4 routing table")?;
                c.add(
                    "network",
                    "rule",
                    &format!("{name}_rule"),
                    json!({"in":source,"priority":table,"lookup":table}),
                )?;
                c.add(
                    "network",
                    "route",
                    &format!("{name}_route"),
                    json!({"interface":name,"target":"0.0.0.0/0","table":table}),
                )?;
                c.add("firewall","zone",name,json!({"name":name,"network":[name],"input":"REJECT","output":"ACCEPT","forward":"REJECT","masq":"1","mtu_fix":"1"}))?;
                c.add(
                    "firewall",
                    "forwarding",
                    &format!("{name}_out"),
                    json!({"src":source,"dest":name}),
                )?;
            }
            let keys = c.call("luci.wireguard", "generateKeyPair", json!({}))?;
            let key = keys["keys"]["priv"]
                .as_str()
                .context("Guest WireGuard tools unavailable")?;
            ensure!(valid_public_key(key), "WireGuard key generation failed");
            c.add("network","interface",name,json!({"proto":"wireguard","private_key":key,"nohostroute":"1","auto":"0","addresses":[self.address]}))?;
            if !self.peer.is_empty() {
                c.add("network",&format!("wireguard_{name}"),&peer_id,json!({
                    "public_key":self.peer,"endpoint_host":self.endpoint,"endpoint_port":self.port,
                    "route_allowed_ips":"0","allowed_ips":self.allowed.split(',').map(str::trim).collect::<Vec<_>>()
                }))?;
            }
        }
        c.apply()?;
        for _ in 0..30 {
            if c.interfaces()?
                .iter()
                .any(|r| r.name == *name && (self.kind == Kind::WireGuard || r.up))
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(500));
        }
        bail!("Saved, but the network has not started yet. Refresh or check LuCI.")
    }
}
// Pair only an unambiguous single-network zone. Never rewrite existing policies.
fn lan_sources(rows: &BTreeMap<String, Value>) -> Vec<String> {
    let network = rows["network"].as_object().unwrap();
    let firewall = rows["firewall"].as_object().unwrap();
    network
        .iter()
        .filter(|(id, s)| {
            let id = id.as_str();
            usable(id)
                && s[".type"] == "interface"
                && s["proto"] == "static"
                && s["device"] == format!("br-{id}")
                && firewall.values().any(|z| {
                    z[".type"] == "zone" && z["name"] == id && values(&z["network"]) == [id]
                })
                && !network
                    .values()
                    .any(|r| r[".type"] == "rule" && r["in"] == id)
                && !firewall
                    .values()
                    .any(|r| r[".type"] == "forwarding" && r["src"] == id)
        })
        .map(|(id, _)| id.clone())
        .collect()
}
fn values(v: &Value) -> Vec<&str> {
    if let Some(s) = v.as_str() {
        vec![s]
    } else {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    }
}

pub enum Action {
    Refresh,
    Check,
    Switch(String, bool),
    Create(Form),
    Preview,
}
#[derive(Default)]
pub struct State {
    pub rows: Vec<Interface>,
    pub sources: Vec<String>,
    pub checks: Option<(bool, bool)>,
    pub preview: Option<Profile>,
    pub peers: usize,
    pub wifi: usize,
    pub pools: usize,
    pub rules: usize,
}
pub fn run(port: u16, action: Action, demo: bool) -> Result<State> {
    let c = Client::connect(port)?;
    let mut state = State::default();
    let preview = matches!(action, Action::Preview);
    match action {
        Action::Refresh | Action::Preview => (),
        Action::Check => {
            let check = c.call("flint.lab", "check", json!({}))?;
            state.checks = Some((check["firewall"] == true, check["wireguard"] == true));
        }
        Action::Switch(id, up) => {
            ensure!(
                usable(&id)
                    && c.interfaces()?
                        .iter()
                        .any(|r| r.name == id && r.device != "eth0"),
                "Reserved or missing interface"
            );
            c.toggle(&id, up)?;
        }
        Action::Create(ref form) => form.install(&c)?,
    }
    state.rows = c.interfaces()?;
    let configs = c.read()?;
    state.sources = lan_sources(&configs);
    if demo {
        state
            .sources
            .retain(|name| !matches!(name.as_str(), "iot" | "lan"));
    }
    for (name, file) in &configs {
        for (id, s) in file.as_object().unwrap() {
            if id == "labmgmt" {
                continue;
            }
            match (name.as_str(), s[".type"].as_str().unwrap_or("")) {
                ("network", kind) if kind.starts_with("wireguard_") => state.peers += 1,
                ("wireless", "wifi-iface") => state.wifi += 1,
                ("dhcp", "dhcp") if s["ignore"] != "1" => state.pools += 1,
                ("firewall", "rule") => state.rules += 1,
                _ => (),
            }
        }
    }
    if preview {
        state.preview = Some(Profile::from_guest(&configs, demo)?);
    }
    Ok(state)
}

pub fn smoke(port: u16) -> Result<Profile> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let client = Client::connect(port)?;
    let lan = Form {
        name: "studio".into(),
        address: "192.168.53.1/24".into(),
        ssid: "Studio Test".into(),
        ..Default::default()
    };
    lan.install(&client)?;
    let wg = Form {
        kind: Kind::WireGuard,
        name: "wg_studio".into(),
        address: "10.9.0.2/32".into(),
        peer: STANDARD.encode([4u8; 32]),
        endpoint: "192.0.2.5".into(),
        port: "51820".into(),
        allowed: "0.0.0.0/0, 10.9.0.0/24".into(),
        source: "studio".into(),
        ..Default::default()
    };
    wg.install(&client)?;
    client.toggle("wg_studio", true)?;
    let dump = client.call("network.interface", "dump", json!({}))?;
    let status = dump["interface"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["interface"] == "wg_studio")
        .context("Missing tunnel")?;
    ensure!(
        status["route"].as_array().is_some_and(|routes| routes
            .iter()
            .any(|r| r["target"] == "0.0.0.0" && r["table"] == 2000)),
        "Missing guest policy route: {}",
        status["route"]
    );
    client.toggle("wg_studio", false)?;
    let check = run(port, Action::Check, true)?;
    ensure!(
        check.checks == Some((true, true)),
        "Guest firewall or WireGuard loopback failed"
    );
    let export = run(port, Action::Preview, true)?.preview.unwrap();
    let preview = export.preview();
    for field in [
        "studio",
        "config rule wg_studio_rule",
        "config forwarding wg_studio_out",
        "option lookup '2000'",
        "Studio Test",
        "wireguard_wg_studio",
        "192.0.2.5",
        "10.9.0.0/24",
        "192.168.53.1",
    ] {
        ensure!(preview.contains(field), "Export missing {field}");
    }
    for field in [
        "labmgmt",
        "wg_demo",
        "private_key",
        "placeholder",
        "Flint Lab",
        "10.0.2.15",
    ] {
        ensure!(
            !preview.contains(field),
            "Unexpected VM or sensitive data in export"
        );
    }
    println!(
        "LAN, DHCP, Wi-Fi, IPv4 policy route, WireGuard up/down, handshake and filtered export passed"
    );
    Ok(export)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_names_and_subnets() {
        let mut f = Form {
            name: "labmgmt".into(),
            address: "192.168.1.1/24".into(),
            ..Default::default()
        };
        assert!(f.validate().is_err());
        f.name = "studio".into();
        assert!(f.validate().is_ok());
        f.address = "10.0.2.1/24".into();
        assert!(f.validate().is_err());
        f.address = "192.168.1.120/24".into();
        assert!(f.validate().is_err());
        f.kind = Kind::WireGuard;
        f.peer = "invalid".into();
        assert!(f.validate().is_err());
    }
}
