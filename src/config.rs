//! Only translate known declarative UCI sections. Never restore an archive.
use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

const MAX: u64 = 1024 * 1024;
#[derive(Clone, Default)]
pub struct Profile {
    files: BTreeMap<String, String>,
    pub interfaces: usize,
    pub wifi: usize,
    pub pools: usize,
    pub rules: usize,
    pub vpn: usize,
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
                if !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    || matches!(id, "loopback" | "labmgmt")
                {
                    kind.clear();
                    continue;
                }
                match (name, kind.as_str()) {
                    ("network", "interface") => self.interfaces += 1,
                    ("network", "device")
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
                if kind == "device" {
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
                "interface" => "proto device ipaddr netmask disabled mtu metric ip6assign",
                "device" => "type name igmp_snooping multicast_querier",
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
            }
            if field == "proto"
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
            if field == "encryption" && value != "none" && !synthetic_key {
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

    pub fn write(&self, file: File) -> Result<()> {
        let mut archive = tar::Builder::new(file);
        for (name, data) in &self.files {
            let mut header = tar::Header::new_ustar();
            header.set_mode(0o600);
            header.set_size(data.len() as u64);
            header.set_cksum();
            archive.append_data(&mut header, name, data.as_bytes())?;
        }
        archive.finish()?;
        Ok(())
    }
    pub fn reasons(&self) -> impl Iterator<Item = (&String, &usize)> {
        self.reasons.iter()
    }
    pub fn summary(&self) -> String {
        format!(
            "{} interfaces  ·  {} Wi-Fi entries\n{} DHCP pools  ·  {} firewall rules\n{} VPNs offline  ·  {} skipped sections",
            self.interfaces, self.wifi, self.pools, self.rules, self.vpn, self.skipped
        )
    }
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
}
