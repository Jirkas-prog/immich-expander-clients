use crate::settings::{is_tail, mac, Settings};
use std::{collections::HashMap, ffi::CStr, io, net::Ipv4Addr, ptr};
use windows::Win32::{Networking::NetworkListManager::*, System::Com::*};
use windows_sys::Win32::{
    Foundation::ERROR_BUFFER_OVERFLOW,
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS},
};

#[derive(Clone, Debug)]
pub struct Lan {
    pub id: String,
    pub name: String,
    pub address: Ipv4Addr,
    pub gateway_mac: Option<String>,
    pub prefix: u8,
}
#[derive(Clone, Default, Debug)]
pub struct Networks {
    pub lans: Vec<Lan>,
    pub tail: Option<Ipv4Addr>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Route {
    pub address: Ipv4Addr,
    pub peer: Option<Ipv4Addr>,
    pub prefix: u8,
    pub port: u16,
}
impl Route {
    pub fn accepts(self, ip: Ipv4Addr) -> bool {
        if let Some(peer) = self.peer {
            return ip == peer;
        }
        let mask = u32::MAX
            .checked_shl(32 - u32::from(self.prefix))
            .unwrap_or(0);
        ip.is_private() && (u32::from(ip) & mask) == (u32::from(self.address) & mask)
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Off,
    NoTail,
    Away,
    NoLan,
    Ready,
}
pub fn decide(s: &Settings, n: &Networks, trial: bool) -> (Option<Ipv4Addr>, Option<Route>, Mode) {
    let matched = n.lans.iter().find(|l| {
        (!s.network.is_empty() && l.id.eq_ignore_ascii_case(&s.network))
            || (!s.gateway.is_empty()
                && l.gateway_mac.is_some()
                && l.gateway_mac == mac(&s.gateway))
    });
    let lan = matched.or_else(|| (!s.home_only).then(|| n.lans.first()).flatten());
    let tail = !s.peer.is_empty();
    let address = if tail { n.tail } else { lan.map(|l| l.address) };
    let mode = if !s.enabled {
        Mode::Off
    } else if tail && n.tail.is_none() {
        Mode::NoTail
    } else if s.home_only && matched.is_none() && !(tail && trial) {
        Mode::Away
    } else if address.is_none() {
        Mode::NoLan
    } else {
        Mode::Ready
    };
    let route = if mode == Mode::Ready {
        address.map(|a| Route {
            address: a,
            peer: if tail {
                s.peer.parse().ok()
            } else {
                s.firewall_lan_peer.parse().ok()
            },
            prefix: lan.map_or(32, |l| l.prefix),
            port: s.port,
        })
    } else {
        None
    };
    (address, route, mode)
}
fn network_names() -> windows::core::Result<HashMap<String, (String, String)>> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        let _com = Com;
        let mgr: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let list = mgr.GetNetworkConnections()?;
        let mut result = HashMap::new();
        loop {
            let mut slots = [None];
            let mut count = 0;
            list.Next(&mut slots, Some(&mut count))?;
            if count == 0 {
                break;
            }
            if let Some(connection) = slots[0].take() {
                let network = connection.GetNetwork()?;
                result.insert(
                    format!("{:?}", connection.GetAdapterId()?).to_ascii_lowercase(),
                    (
                        format!("{{{:?}}}", network.GetNetworkId()?),
                        network.GetName()?.to_string(),
                    ),
                );
            }
        }
        Ok(result)
    }
}
unsafe fn ip(a: SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    if a.lpSockaddr.is_null() || (*a.lpSockaddr).sa_family != AF_INET {
        return None;
    }
    Some(Ipv4Addr::from(
        (*(a.lpSockaddr as *const SOCKADDR_IN))
            .sin_addr
            .S_un
            .S_addr
            .to_ne_bytes(),
    ))
}
unsafe fn wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}
fn gateway_mac(gate: Ipv4Addr, src: Ipv4Addr) -> Option<String> {
    let mut bytes = [0u32; 2];
    let mut size = 6;
    let code = unsafe {
        SendARP(
            u32::from_ne_bytes(gate.octets()),
            u32::from_ne_bytes(src.octets()),
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 || size != 6 {
        return None;
    }
    let data = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<u8>(), 6) };
    Some(data.iter().map(|b| format!("{b:02X}")).collect())
}
pub fn discover() -> io::Result<Networks> {
    // Tailscale can remain available even if Network List Manager is stopped.
    // Never invent a trusted LAN profile for an unidentified adapter.
    let names = network_names().unwrap_or_default();
    let mut size = 16 * 1024u32;
    loop {
        let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let code = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                GAA_FLAG_INCLUDE_GATEWAYS,
                ptr::null(),
                first,
                &mut size,
            )
        };
        if code == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let mut result = Networks::default();
        unsafe {
            let mut current = first;
            while let Some(a) = current.as_ref() {
                current = a.Next;
                if a.OperStatus != IfOperStatusUp || a.AdapterName.is_null() {
                    continue;
                }
                let guid = CStr::from_ptr(a.AdapterName.cast())
                    .to_string_lossy()
                    .trim_matches(['{', '}'])
                    .to_ascii_lowercase();
                let tail = wide(a.FriendlyName).eq_ignore_ascii_case("Tailscale")
                    || wide(a.Description).eq_ignore_ascii_case("Tailscale Tunnel");
                let physical = a.IfType == 6 || a.IfType == 71;
                let mut unicast = a.FirstUnicastAddress;
                while let Some(u) = unicast.as_ref() {
                    unicast = u.Next;
                    let Some(address) = ip(u.Address) else {
                        continue;
                    };
                    if tail && is_tail(address) {
                        result.tail = Some(address);
                        continue;
                    }
                    if !physical || !address.is_private() {
                        continue;
                    }
                    let Some((id, name)) = names.get(&guid) else {
                        continue;
                    };
                    let mut gateway = a.FirstGatewayAddress;
                    let mut mac = None;
                    let scope = Route {
                        address,
                        peer: None,
                        prefix: u.OnLinkPrefixLength.min(32),
                        port: 0,
                    };
                    while let Some(g) = gateway.as_ref() {
                        gateway = g.Next;
                        if let Some(addr) = ip(g.Address).filter(|x| scope.accepts(*x)) {
                            mac = gateway_mac(addr, address);
                            if mac.is_some() {
                                break;
                            }
                        }
                    }
                    result.lans.push(Lan {
                        id: id.clone(),
                        name: name.clone(),
                        address,
                        gateway_mac: mac,
                        prefix: scope.prefix,
                    });
                }
            }
        }
        return Ok(result);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn away_and_trial() {
        let mut s = Settings::default();
        s.peer = "100.64.1.1".into();
        let nets = Networks {
            lans: vec![],
            tail: Some("100.64.1.2".parse().unwrap()),
        };
        assert_eq!(decide(&s, &nets, false).2, Mode::Away);
        let route = decide(&s, &nets, true).1.unwrap();
        assert!(route.accepts(s.peer.parse().unwrap()));
        assert!(!route.accepts("100.64.1.3".parse().unwrap()));
        s.enabled = false;
        assert!(decide(&s, &nets, true).1.is_none());
    }
    #[test]
    fn selected_lan_is_scoped() {
        let lan = Lan {
            id: "{ID}".into(),
            name: "Home".into(),
            address: "192.168.1.2".parse().unwrap(),
            prefix: 24,
            gateway_mac: None,
        };
        let n = Networks {
            lans: vec![lan],
            tail: None,
        };
        let mut s = Settings::default();
        assert!(decide(&s, &n, true).1.is_none());
        s.network = "{id}".into();
        let r = decide(&s, &n, false).1.unwrap();
        assert!(r.accepts("192.168.1.3".parse().unwrap()));
        assert!(!r.accepts("192.168.2.3".parse().unwrap()));
        s.firewall_lan_peer = "192.168.1.3".into();
        let endpoint = decide(&s, &n, false).1.unwrap();
        assert!(endpoint.accepts("192.168.1.3".parse().unwrap()));
        assert!(!endpoint.accepts("192.168.1.4".parse().unwrap()));
    }
}
