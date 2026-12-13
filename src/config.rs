//! Only translate known declarative UCI sections. Never restore an archive.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::Path,
};

const MAX: u64 = 1024 * 1024;
#[derive(Clone, Default)]
pub struct Profile {
    files: BTreeMap<String, String>,
    pub interfaces: usize,
    pub wifi: usize,
    pub pools: usize,
    pub rules: usize,
    pub vpn: usize,
    pub peers: usize,
    skipped: usize,
    reasons: BTreeMap<String, usize>,
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self> {
        let archive = File::open(path)?;
        ensure!(
            archive.metadata()?.len() <= 64 * MAX,
            "Backup exceeds 64 MiB"
        );
        let mut tar = tar::Archive::new(GzDecoder::new(archive).take(128 * MAX));
        let mut profile = Self::default();
        for entry in tar.entries()?.raw(true) {
            let mut entry = entry.context("Invalid backup archive")?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let raw = entry.path_bytes();
            let raw = raw.strip_prefix(b"./").unwrap_or(&raw);
            let name = match raw {
                b"etc/config/network" => "network",
                b"etc/config/firewall" => "firewall",
                b"etc/config/dhcp" => "dhcp",
                b"etc/config/wireless" => "wireless",
                _ => continue,
            };
            ensure!(
                entry.size() <= MAX && !profile.files.contains_key(name),
                "Oversized or duplicate {name}"
            );
            let mut contents = String::new();
            entry.read_to_string(&mut contents)?;
            profile.translate(name, &contents)?;
        }
        ensure!(
            profile.interfaces > 0,
            "Choose a sysupgrade .tar.gz with etc/config/network"
        );
        Ok(profile)
    }

    fn translate(&mut self, name: &str, text: &str) -> Result<()> {
        self.filter(name, text, false)
    }
    fn filter(&mut self, name: &str, text: &str, export: bool) -> Result<()> {
        let mut data = String::new();
        let mut kind = String::new();
        let mut synthetic_key = false;
        for line in text.lines() {
            let parts = shlex::split(line).context("Unsupported UCI quoting")?;
            let Some(cmd) = parts.first() else { continue };
            if cmd == "config" {
                ensure!((2..=3).contains(&parts.len()), "Malformed {name} section");
                kind = parts[1].clone();
                let id = parts.get(2).map(String::as_str).unwrap_or("");
                synthetic_key = false;
                if !kind
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                    || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    || matches!(id, "loopback" | "labmgmt")
                {
                    kind.clear();
                    continue;
                }
                match (name, kind.as_str()) {
                    ("network", "interface") => self.interfaces += 1,
                    ("network", peer) if peer.starts_with("wireguard_") && peer.len() > 10 => {
                        self.peers += 1
                    }
                    ("network", "route" | "route6" | "rule" | "rule6" | "device")
                    | ("wireless", "wifi-device")
                    | ("firewall", "zone" | "defaults" | "forwarding" | "redirect") => (),
                    ("wireless", "wifi-iface") => self.wifi += 1,
                    ("firewall", "rule") => self.rules += 1,
                    ("dhcp", "dhcp") => self.pools += 1,
                    _ => {
                        self.skipped += 1;
                        *self
                            .reasons
                            .entry(format!(
                                "{name} / {}",
                                kind.chars().take(40).collect::<String>()
                            ))
                            .or_default() += 1;
                        kind.clear();
                        continue;
                    }
                }
                data.push_str(&format!("\nconfig {kind} {id}\n"));
                if kind == "wifi-device" {
                    data.push_str(" option type 'mac80211'\n")
                }
                if !export && kind == "device" {
                    data.push_str(" option bridge_empty '1'\n")
                }
                continue;
            }
            if kind.is_empty() {
                continue;
            }
            ensure!(
                parts.len() == 3 && matches!(cmd.as_str(), "option" | "list"),
                "Unsupported {name} directive"
            );
            let field = parts[1].as_str();
            let mut value = parts[2].as_str();
            let fields = match kind.as_str() {
                "interface" => {
                    "proto device ipaddr netmask disabled mtu metric ip6assign ip6addr gateway dns addresses listen_port ip4table ip6table"
                }
                "device" => "type name igmp_snooping multicast_querier",
                "route" | "route6" => "interface target gateway metric table disabled onlink",
                "rule" | "rule6" if name == "network" => {
                    "in out src dest priority lookup mark disabled"
                }
                peer if peer.starts_with("wireguard_") => {
                    "description disabled public_key endpoint_host endpoint_port persistent_keepalive allowed_ips route_allowed_ips"
                }
                "wifi-device" => "band channel country disabled htmode",
                "wifi-iface" => {
                    "device mode network ssid encryption disabled hidden isolate ieee80211w"
                }
                "dhcp" => "interface start limit leasetime ignore dhcpv4 dhcpv6 ra",
                "zone" => "name input output forward network masq masq6 mtu_fix",
                "defaults" => "input output forward synflood_protect",
                "forwarding" => "src dest enabled family",
                "rule" | "redirect" => {
                    "name family src dest proto src_ip dest_ip src_port dest_port src_dport target enabled icmp_type limit mark"
                }
                _ => "",
            };
            if !fields.split_ascii_whitespace().any(|k| k == field) {
                continue;
            }
            if field == "proto"
                && kind == "interface"
                && (value.starts_with("wg") || value == "wireguard")
            {
                self.vpn += 1;
                value = "wireguard";
                data.push_str(" option auto '0'\n");
                if !export {
                    data.push_str(" option nohostroute '1'\n");
                }
            }
            if !export
                && field == "proto"
                && kind == "interface"
                && !matches!(value, "static" | "none" | "wireguard")
            {
                data.push_str(" option auto '0'\n");
            }
            if field == "device" && (value.starts_with("eth") || value == "lo") {
                continue;
            }
            if field == "name" && (value == "labmgmt" || value == "eth0") {
                continue;
            }
            if field == "public_key" && !valid_public_key(value) {
                continue;
            }
            if value.split_whitespace().any(|v| v == "labmgmt") {
                continue;
            }
            if !export && field == "encryption" && value != "none" && !synthetic_key {
                data.push_str(" option key 'lab-only-placeholder'\n");
                synthetic_key = true;
            }
            ensure!(
                !value.chars().any(char::is_control),
                "Invalid characters in {name}"
            );
            data.push_str(&format!(
                " {cmd} {field} '{}'\n",
                value.replace('\'', "'\\''")
            ));
        }
        if !data.is_empty() {
            self.files.insert(name.to_owned(), data);
        }
        Ok(())
    }

    /// Serialize only known UCI fields from a committed guest snapshot.
    pub fn from_guest(configs: &BTreeMap<String, Value>, demo: bool) -> Result<Self> {
        let mut result = Self::default();
        for (name, rows) in configs {
            ensure!(
                matches!(name.as_str(), "network" | "wireless" | "firewall" | "dhcp"),
                "Unknown package"
            );
            let mut rows: Vec<_> = rows
                .as_object()
                .context("Missing UCI data")?
                .iter()
                .collect();
            rows.sort_by_key(|(_, s)| s[".index"].as_u64());
            let mut text = String::new();
            for (id, row) in rows {
                let kind = row[".type"].as_str().context("Missing UCI type")?;
                if matches!(id.as_str(), "labmgmt" | "loopback")
                    || (demo
                        && (matches!(
                            id.as_str(),
                            "wg_demo"
                                | "wg_test"
                                | "iot"
                                | "iot_bridge"
                                | "iot_dns"
                                | "iot_dhcp"
                                | "iot2g"
                                | "home"
                        ) || matches!(kind, "wireguard_wg_demo" | "wireguard_wg_test")))
                {
                    continue;
                }
                let section = if row[".anonymous"] == true {
                    ""
                } else {
                    id.as_str()
                };
                ensure!(
                    kind.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                        && section
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                    "Invalid UCI name"
                );
                text.push_str(&format!("config {kind} {section}\n"));
                for (key, value) in row.as_object().context("Invalid UCI section")? {
                    if key.starts_with('.')
                        || matches!(
                            key.as_str(),
                            "key" | "private_key" | "preshared_key" | "password"
                        )
                    {
                        continue;
                    }
                    ensure!(
                        key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                        "Invalid option"
                    );
                    let (cmd, items) = match value.as_array() {
                        Some(values) => ("list", values.as_slice()),
                        None => ("option", std::slice::from_ref(value)),
                    };
                    for item in items {
                        let value = item.as_str().context("Unsupported UCI value")?;
                        ensure!(
                            !value.chars().any(char::is_control),
                            "Unsupported multiline option"
                        );
                        text.push_str(&format!(
                            " {cmd} {key} '{}'\n",
                            value.replace('\'', "'\\''")
                        ));
                    }
                }
            }
            result.filter(name, &text, true)?;
        }
        ensure!(result.interfaces > 0, "No exportable interfaces");
        Ok(result)
    }
    pub fn preview(&self) -> String {
        self.files
            .iter()
            .map(|(name, data)| format!("# etc/config/{name}\n{data}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let gz = flate2::write::GzEncoder::new(tmp.as_file_mut(), flate2::Compression::default());
        self.pack(gz, "etc/config/")?.finish()?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)
            .context("Choose a new filename to avoid replacing an existing backup")?;
        Ok(())
    }
    pub fn write(&self, file: File) -> Result<()> {
        self.pack(file, "")?;
        Ok(())
    }
    fn pack<W: Write>(&self, target: W, prefix: &str) -> Result<W> {
        let mut archive = tar::Builder::new(target);
        for (name, data) in &self.files {
            let mut header = tar::Header::new_ustar();
            header.set_mode(0o600);
            header.set_size(data.len() as u64);
            header.set_cksum();
            archive.append_data(&mut header, format!("{prefix}{name}"), data.as_bytes())?;
        }
        Ok(archive.into_inner()?)
    }
    pub fn reasons(&self) -> impl Iterator<Item = (&String, &usize)> {
        self.reasons.iter()
    }
    pub fn summary(&self) -> String {
        format!(
            "{} interfaces  ·  {} Wi-Fi entries\n{} DHCP pools  ·  {} firewall rules\n{} VPNs offline  ·  {} peers\n{} skipped sections",
            self.interfaces, self.wifi, self.pools, self.rules, self.vpn, self.peers, self.skipped
        )
    }
}

pub fn valid_public_key(key: &str) -> bool {
    STANDARD
        .decode(key)
        .is_ok_and(|bytes| bytes.len() == 32 && bytes.iter().any(|b| *b != 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_private_material() {
        let mut p = Profile::default();
        p.translate("network","config interface 'wg0'\n option proto 'wgclient'\n option private_key 'secret'\nconfig wireguard_wg0\noption public_key 'secret'").unwrap();
        p.translate("wireless","config wifi-iface 'demo'\noption ssid 'Guest WiFi'\noption encryption 'psk2'\noption key 'secret'").unwrap();
        p.translate("firewall", "config include\n option path '/secret'")
            .unwrap();
        assert_eq!((p.interfaces, p.wifi, p.vpn), (1, 1, 1));
        assert!(p.files.values().all(|text| !text.contains("secret")));
        assert!(p.files["wireless"].contains("Guest WiFi"));
        assert!(p.files["network"].contains("auto '0'"));
    }

    #[test]
    fn guest_snapshot_keeps_public_settings_and_reloads_without_credentials() {
        use serde_json::json;
        let key = STANDARD.encode([5; 32]);
        let configs = BTreeMap::from([
            (
                "network".to_owned(),
                json!({
                    "labmgmt":{".type":"interface","ipaddr":"10.0.2.15"},
                    "wg_demo":{".type":"interface","proto":"wireguard"},
                    "wg0":{".type":"interface","proto":"wireguard","private_key":"secret","addresses":["10.4.0.2/32"]},
                    "p":{".type":"wireguard_wg0","public_key":key,"preshared_key":"secret","allowed_ips":["0.0.0.0/0","::/0"],"endpoint_host":"example.org"}
                }),
            ),
            (
                "wireless".to_owned(),
                json!({"studio":{".type":"wifi-iface","ssid":"Sam's Studio","encryption":"psk2","key":"secret"}}),
            ),
            (
                "firewall".to_owned(),
                json!({"test":{".type":"include","path":"/secret"}}),
            ),
        ]);
        let filtered = Profile::from_guest(&configs, true).unwrap();
        let text = filtered.preview();
        for field in [
            "secret",
            "wg_demo",
            "labmgmt",
            "10.0.2.15",
            "placeholder",
            "private_key",
            "preshared_key",
        ] {
            assert!(!text.contains(field));
        }
        assert!(text.contains(&key) && text.contains("::/0"));
        assert!(
            Profile::from_guest(&configs, false)
                .unwrap()
                .preview()
                .contains("wg_demo")
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.tar.gz");
        filtered.export(&path).unwrap();
        assert!(filtered.export(&path).is_err());
        let reload = Profile::load(&path).unwrap();
        assert_eq!((reload.wifi, reload.peers, reload.vpn), (1, 1, 1));
        assert!(reload.files["wireless"].contains("Sam'\\''s Studio"));
        assert!(reload.files["network"].contains("example.org"));
    }
}
