use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{io, net::Ipv4Addr, path::Path};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use winreg::{enums::*, RegKey, RegValue};

const KEY: &str = r"Software\VideoTunnel";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ENTRY: &str = "Immich Expander";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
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
    pub language: String,
}
fn default_limit() -> usize {
    8
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            max_jobs: default_limit(),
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
    pub fn valid(&self) -> bool {
        (1..=8).contains(&self.max_jobs)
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
    pub fn load() -> io::Result<Self> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
        match key.get_value::<String, _>("DesktopSettings") {
            Ok(raw) => {
                let v: Self = serde_json::from_str(&raw)?;
                if !v.valid() {
                    return Err(io::Error::other("Invalid saved settings"));
                }
                Ok(v)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let v = Self {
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
        if !self.valid() {
            return Err(io::Error::other("Invalid settings"));
        }
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
        key.set_value("DesktopSettings", &serde_json::to_string(self)?)
    }
}
pub fn autostart() -> io::Result<bool> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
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
