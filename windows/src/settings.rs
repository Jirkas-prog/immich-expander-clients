use crate::{governor::Limits, hardware::Inventory};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{io, net::Ipv4Addr, path::Path};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use winreg::{enums::*, RegKey, RegValue};

const KEY: &str = r"Software\VideoTunnel";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ENTRY: &str = "Immich Expander";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    pub limits: Limits,
    pub encoders: [String; 3],
    pub extra_h264: String,
    pub finish_on_input: bool,
}

impl Performance {
    pub fn valid(&self) -> bool {
        let l = self.limits;
        (1..=100).contains(&l.cpu_percent)
            && (1..=100).contains(&l.gpu_percent)
            && l.max_cores <= 1024
            && l.idle_seconds <= 86400
            && self
                .encoders
                .iter()
                .chain([&self.extra_h264])
                .all(|s| s.len() <= 256)
    }

    pub fn waiting(&self, idle_seconds: u32) -> bool {
        self.limits.idle_seconds > idle_seconds
    }
}

// One atomic registry value shared with newly launched FFmpeg processes.
pub fn store_hardware(inventory: &Inventory) -> io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
    key.set_value("DetectedDevices", &serde_json::to_string(inventory)?)
}

pub fn hardware() -> io::Result<Inventory> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY)?;
    let raw: String = key.get_value("DetectedDevices")?;
    Ok(serde_json::from_str(&raw)?)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    // Absent in older installations: upgrades must not restart setup.
    #[serde(default)]
    pub setup_pending: bool,
    #[serde(default)]
    pub setup_deferred: bool,
    #[serde(default)]
    pub performance: Performance,
    #[serde(default)]
    pub ai: crate::ai::Policy,
    #[serde(default = "default_limit")]
    pub max_jobs: usize,
    pub enabled: bool,
    #[serde(default)]
    pub drain: bool,
    pub home_only: bool,
    pub network: String,
    pub gateway: String,
    pub peer: String,
    #[serde(default)]
    pub firewall_lan_peer: String,
    pub port: u16,
    #[serde(default)]
    pub language: String,
}
fn default_limit() -> usize {
    8
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            performance: Performance::default(),
            ai: crate::ai::Policy::default(),
            setup_pending: true,
            setup_deferred: false,
            max_jobs: 1,
            enabled: true,
            drain: false,
            home_only: true,
            network: String::new(),
            gateway: String::new(),
            peer: String::new(),
            firewall_lan_peer: String::new(),
            port: 5050,
            language: String::new(),
        }
    }
}
pub fn is_tail(ip: Ipv4Addr) -> bool {
    let b = ip.octets();
    b[0] == 100 && (64..=127).contains(&b[1])
}
pub fn mac(value: &str) -> Option<String> {
    let s = value.trim().replace([':', '-'], "").to_ascii_uppercase();
    (s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}
impl Settings {
    pub fn needs_guide(&self) -> bool {
        self.setup_pending && !self.setup_deferred
    }

    pub fn start_hidden(&self, tray: bool, test_peer: bool) -> bool {
        test_peer || (tray && !self.needs_guide())
    }

    pub fn valid(&self) -> bool {
        (1..=8).contains(&self.max_jobs)
            && (1..=8).contains(&self.ai.limit)
            && self.performance.valid()
            && self.port >= 1024
            && (self.firewall_lan_peer.is_empty()
                || self
                    .firewall_lan_peer
                    .parse::<Ipv4Addr>()
                    .is_ok_and(|ip| ip.is_private()))
            && (self.gateway.is_empty() || mac(&self.gateway).is_some())
            && (self.peer.is_empty() || self.peer.parse::<Ipv4Addr>().is_ok_and(is_tail))
            && matches!(self.language.as_str(), "" | "en" | "cs")
    }
    fn decode(raw: &str) -> io::Result<Self> {
        let settings: Self = serde_json::from_str(raw)?;
        if !settings.valid() {
            return Err(io::Error::other("Invalid saved settings"));
        }
        Ok(settings)
    }

    fn encode(&self) -> io::Result<String> {
        if !self.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid settings",
            ));
        }
        Ok(serde_json::to_string(self)?)
    }

    pub fn load() -> io::Result<Self> {
        let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY) {
            Ok(key) => key,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        match key.get_value::<String, _>("DesktopSettings") {
            Ok(raw) => Self::decode(&raw),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let legacy = key.get_raw_value("Pairing").is_ok()
                    && ["Enabled", "HomeOnly", "PeerIPv4", "Network", "HomeGateway"]
                        .iter()
                        .any(|name| key.get_raw_value(name).is_ok());
                let v = Self {
                    setup_pending: !legacy,
                    max_jobs: if legacy { default_limit() } else { 1 },
                    enabled: key.get_value::<u32, _>("Enabled").unwrap_or(1) != 0,
                    home_only: key.get_value::<u32, _>("HomeOnly").unwrap_or(1) != 0,
                    peer: key.get_value("PeerIPv4").unwrap_or_default(),
                    network: key.get_value("Network").unwrap_or_default(),
                    gateway: key.get_value("HomeGateway").unwrap_or_default(),
                    ..Self::default()
                };
                if v.valid() {
                    Ok(v)
                } else {
                    Err(io::Error::other("Invalid legacy network settings"))
                }
            }
            Err(e) => Err(e),
        }
    }
    pub fn save(&self) -> io::Result<()> {
        let raw = self.encode()?;
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
        key.set_value("DesktopSettings", &raw)
    }
}
pub fn autostart() -> io::Result<bool> {
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    match key.get_value::<String, _>(ENTRY) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
pub fn set_autostart(enable: bool, exe: &Path) -> io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if enable {
        key.set_value(ENTRY, &format!("\"{}\" --tray", exe.display()))
    } else {
        match key.delete_value(ENTRY) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }
}
fn dpapi(input: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    unsafe {
        let src = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_ptr() as *mut u8,
        };
        let mut dest = CRYPT_INTEGER_BLOB::default();
        let ok = if protect {
            CryptProtectData(
                &src,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dest,
            )
        } else {
            CryptUnprotectData(
                &src,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dest,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(dest.pbData, dest.cbData as usize).to_vec();
        LocalFree(dest.pbData.cast());
        Ok(result)
    }
}
// Diagnostics must never create a new identity for an unpaired installation.
pub fn pairing_readable() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(KEY)
        .and_then(|key| key.get_raw_value("Pairing"))
        .and_then(|value| dpapi(&value.bytes, false))
        .is_ok_and(|bytes| bytes.len() == 32)
}

pub fn secret() -> io::Result<String> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
    let raw = match key.get_raw_value("Pairing") {
        Ok(value) => dpapi(&value.bytes, false)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut raw = vec![0; 32];
            if unsafe {
                BCryptGenRandom(
                    std::ptr::null_mut(),
                    raw.as_mut_ptr(),
                    32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            } != 0
            {
                return Err(io::Error::other("Random generation failed"));
            }
            let data = dpapi(&raw, true)?;
            key.set_raw_value(
                "Pairing",
                &RegValue {
                    bytes: data.into(),
                    vtype: REG_BINARY,
                },
            )?;
            raw
        }
        Err(e) => return Err(e),
    };
    if raw.len() != 32 {
        return Err(io::Error::other("Invalid pairing key"));
    }
    Ok(STANDARD.encode(raw))
}
pub fn pair_code(address: Ipv4Addr, settings: &Settings, key: &str) -> String {
    let version = if settings.peer.is_empty() {
        "VT1."
    } else {
        "VT2."
    };
    format!(
        "{}{}",
        version,
        STANDARD.encode(format!("{}:{}|{}", address, settings.port, key))
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ai_is_opt_in_on_upgrade_and_independent_of_video() {
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old.as_object_mut().unwrap().remove("ai");
        let mut cfg = Settings::decode(&old.to_string()).unwrap();
        assert_eq!(cfg.ai.tasks, [false; 3]);
        cfg.ai.tasks = [true, false, true];
        cfg.ai.limit = 2;
        assert_eq!(Settings::decode(&cfg.encode().unwrap()).unwrap(), cfg);
        assert_eq!(cfg.max_jobs, 1);
        cfg.ai.limit = 0;
        assert!(cfg.encode().is_err());
        cfg.ai.limit = 9;
        assert!(cfg.encode().is_err());
    }

    #[test]
    fn language_roundtrip_preserves_setup_pairing_and_limits() {
        let fresh = Settings::default();
        assert!(fresh.language.is_empty() && fresh.needs_guide());
        let migrated = Settings::decode(
            r#"{
            "enabled":true, "home_only":true, "network":"Studio", "gateway":"",
            "port":5051, "peer":"100.64.0.1", "max_jobs":4, "language":"en",
            "performance":{"limits":{"idle_seconds":60},"extra_h264":"example"}
        }"#,
        )
        .unwrap();
        assert!(!migrated.needs_guide());
        assert_eq!(migrated.language, "en");
        let mut legacy = serde_json::to_value(&migrated).unwrap();
        legacy.as_object_mut().unwrap().remove("language");
        let old = Settings::decode(&legacy.to_string()).unwrap();
        assert!(old.language.is_empty() && !old.needs_guide());
        for mut cfg in [fresh, migrated, old] {
            let address = Ipv4Addr::new(100, 64, 0, 2);
            let pairing = pair_code(address, &cfg, "test");
            let mut expected = cfg.clone();
            for language in ["cs", "en", "cs"] {
                cfg.language = language.to_owned();
                cfg = Settings::decode(&cfg.encode().unwrap()).unwrap();
                expected.language = language.to_owned();
                assert_eq!(cfg, expected);
                assert_eq!(pair_code(address, &cfg, "test"), pairing);
            }
            cfg.language = "unsupported".into();
            assert_eq!(
                cfg.encode().unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
    #[test]
    fn new_computer_has_no_network_or_device_binding() {
        let fresh = Settings::default();
        assert!(fresh.setup_pending && fresh.home_only);
        assert!(fresh.network.is_empty() && fresh.peer.is_empty() && fresh.gateway.is_empty());
        assert!(fresh.performance.encoders.iter().all(String::is_empty));
        assert_eq!(fresh.max_jobs, 1);
        assert!(fresh.valid());
    }
    #[test]
    fn setup_visibility_survives_tray_launch_and_explicit_deferral() {
        let mut cfg = Settings::default();
        assert!(!cfg.start_hidden(true, false));
        assert!(cfg.start_hidden(false, true));
        cfg.language = "cs".into();
        assert!(!cfg.start_hidden(true, false));
        cfg.setup_deferred = true;
        let mut restored: Settings =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert!(restored.setup_pending && !restored.needs_guide());
        assert!(restored.start_hidden(true, false));
        assert!(!restored.start_hidden(false, false));
        restored.setup_deferred = false;
        restored.setup_pending = false;
        assert!(restored.start_hidden(true, false));
    }
    #[test]
    fn existing_settings_keep_their_limits_and_activity_policy() {
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old.as_object_mut().unwrap().remove("performance");
        old.as_object_mut().unwrap().remove("setup_pending");
        old.as_object_mut().unwrap().remove("setup_deferred");
        old["max_jobs"] = 4.into();
        let mut cfg: Settings = serde_json::from_value(old).unwrap();
        assert_eq!(cfg.max_jobs, 4);
        assert!(!cfg.setup_pending);
        assert!(cfg.start_hidden(true, false));
        assert_eq!(cfg.performance.limits.cpu_percent, 100);
        assert!(!cfg.performance.waiting(0));
        cfg.performance.limits.idle_seconds = 60;
        assert!(cfg.performance.waiting(59));
        assert!(!cfg.performance.waiting(60));
        cfg.performance.limits.gpu_percent = 101;
        assert!(!cfg.valid());
    }
    #[test]
    fn user_secret_roundtrip() {
        let data = [73u8; 32];
        let ciphertext = dpapi(&data, true).unwrap();
        assert_ne!(ciphertext.as_slice(), data.as_slice());
        assert_eq!(dpapi(&ciphertext, false).unwrap(), data);
    }
    #[test]
    fn tail_and_gateway() {
        assert!(is_tail("100.64.0.1".parse().unwrap()));
        assert!(!is_tail("100.128.1.1".parse().unwrap()));
        assert_eq!(mac("aa:bb:00:11:22:ff").as_deref(), Some("AABB001122FF"));
        assert!(mac("BAD").is_none());
    }
    #[test]
    fn pairing_compatibility() {
        let mut s = Settings::default();
        s.peer = "100.64.0.1".into();
        let c = pair_code("100.64.0.2".parse().unwrap(), &s, "test");
        assert_eq!(&c[..4], "VT2.");
        assert_eq!(STANDARD.decode(&c[4..]).unwrap(), b"100.64.0.2:5050|test");
    }
}
