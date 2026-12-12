//! Finds printers on the LAN over mDNS while the settings page is open.
//!
//! Moonraker's zeroconf component advertises `_moonraker._tcp`. Snapmaker
//! printers (the U1) advertise only `_snapmaker._tcp`, whose port is MQTT, so
//! for those Moonraker's default port is assumed. Either way a candidate is
//! only offered once `server.info` answers on it.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent};
use printwrangler_core::config::DEFAULT_MOONRAKER_PORT;
use serde::Serialize;

use crate::runtime::Event;

const MOONRAKER: &str = "_moonraker._tcp.local.";
const SNAPMAKER: &str = "_snapmaker._tcp.local.";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub name: String,
    /// What to put in the printer's `host` setting.
    pub host: String,
    pub kind: &'static str,
}

/// Stops browsing when dropped.
pub struct Discovery {
    stop: Arc<AtomicBool>,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn start(events: Sender<Event>) -> Discovery {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let _ = thread::Builder::new()
        .name("discover".into())
        .spawn(move || {
            if let Err(e) = browse(&events, &flag) {
                eprintln!("printwrangler: printer discovery: {e}");
            }
        });
    Discovery { stop }
}

fn browse(events: &Sender<Event>, stop: &AtomicBool) -> Result<(), String> {
    let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
    let receivers = [MOONRAKER, SNAPMAKER].map(|ty| daemon.browse(ty).map_err(|e| e.to_string()));
    let agent = crate::tls::http_agent(false);
    let mut found: BTreeMap<String, Found> = BTreeMap::new();

    while !stop.load(Ordering::Relaxed) {
        let mut changed = false;
        for rx in receivers.iter().flatten() {
            while let Ok(event) = rx.try_recv() {
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        if found.contains_key(&info.fullname) {
                            continue;
                        }
                        let Some(ip) = pick_address(info.addresses.iter().map(|a| a.to_ip_addr()))
                        else {
                            continue;
                        };
                        let (port, kind) = if info.ty_domain == MOONRAKER {
                            (info.port, "moonraker")
                        } else {
                            (DEFAULT_MOONRAKER_PORT, "snapmaker")
                        };
                        let host = host_string(ip, port);
                        if !is_moonraker(&agent, &host) {
                            continue;
                        }
                        let name = info
                            .get_property_val_str("device_name")
                            .filter(|n| !n.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| mdns_sd::instance_name_unescaped(&info.fullname));
                        found.insert(info.fullname.clone(), Found { name, host, kind });
                        changed = true;
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        changed |= found.remove(&fullname).is_some();
                    }
                    _ => {}
                }
            }
        }
        if changed
            && events
                .send(Event::Discovered(found.values().cloned().collect()))
                .is_err()
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    if let Ok(done) = daemon.shutdown() {
        let _ = done.recv_timeout(Duration::from_secs(1));
    }
    Ok(())
}

/// IPv4 first, then non-link-local IPv6 (link-local needs a scope id).
fn pick_address(addrs: impl Iterator<Item = IpAddr>) -> Option<IpAddr> {
    let mut v6 = None;
    for a in addrs {
        match a {
            IpAddr::V4(_) => return Some(a),
            IpAddr::V6(v) if !v.is_unicast_link_local() => v6 = Some(a),
            IpAddr::V6(_) => {}
        }
    }
    v6
}

fn host_string(ip: IpAddr, port: u16) -> String {
    let ip = match ip {
        IpAddr::V6(v) => format!("[{v}]"),
        IpAddr::V4(v) => v.to_string(),
    };
    if port == DEFAULT_MOONRAKER_PORT {
        ip
    } else {
        format!("{ip}:{port}")
    }
}

fn is_moonraker(agent: &ureq::Agent, host: &str) -> bool {
    let url = format!("http://{}/server/info", with_port(host));
    let Ok(mut response) = agent.get(&url).call() else {
        return false;
    };
    response
        .body_mut()
        .read_to_string()
        .is_ok_and(|body| body.contains("moonraker_version"))
}

fn with_port(host: &str) -> String {
    let has_port = host.rsplit_once(':').is_some_and(|(h, p)| {
        (!h.contains(':') || h.ends_with(']')) && p.chars().all(|c| c.is_ascii_digit())
    });
    if has_port {
        host.to_owned()
    } else {
        format!("{host}:{DEFAULT_MOONRAKER_PORT}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_hosts() {
        let v4: IpAddr = "10.10.10.104".parse().unwrap();
        let ll: IpAddr = "fe80::1".parse().unwrap();
        let v6: IpAddr = "2001:db8::5".parse().unwrap();
        assert_eq!(pick_address([ll, v6, v4].into_iter()), Some(v4));
        assert_eq!(pick_address([ll, v6].into_iter()), Some(v6));
        assert_eq!(pick_address([ll].into_iter()), None);

        assert_eq!(host_string(v4, 7125), "10.10.10.104");
        assert_eq!(host_string(v4, 7126), "10.10.10.104:7126");
        assert_eq!(host_string(v6, 80), "[2001:db8::5]:80");

        assert_eq!(with_port("10.10.10.104"), "10.10.10.104:7125");
        assert_eq!(with_port("10.10.10.104:80"), "10.10.10.104:80");
        assert_eq!(with_port("[2001:db8::5]"), "[2001:db8::5]:7125");
        assert_eq!(with_port("[2001:db8::5]:80"), "[2001:db8::5]:80");
    }
}
