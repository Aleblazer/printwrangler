//! The printer list, read from `$XDG_CONFIG_HOME/printwall/config.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MOONRAKER_PORT: u16 = 7125;
pub const DEFAULT_WEB_PORT: u16 = 80;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Config {
    #[serde(default, rename = "printer")]
    pub printers: Vec<PrinterConfig>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PrinterConfig {
    /// Shown on the tile. Defaults to the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `10.0.0.5`, `voron.local`, `voron.local:7125` or `http://voron.local:7125`.
    /// A port here is Moonraker's port.
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moonraker_port: Option<u16>,
    /// Port of the web front end (Mainsail/Fluidd/nginx) that relative camera URLs live on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_port: Option<u16>,
    /// Moonraker webcam names not to show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_cameras: Vec<String>,
}

impl PrinterConfig {
    pub fn from_host(host: &str) -> Self {
        Self {
            name: None,
            host: host.to_owned(),
            moonraker_port: None,
            web_port: None,
            hidden_cameras: Vec::new(),
        }
    }

    pub fn endpoint(&self) -> Endpoint {
        let (host, port) = split_host(&self.host);
        Endpoint {
            moonraker_port: self
                .moonraker_port
                .or(port)
                .unwrap_or(DEFAULT_MOONRAKER_PORT),
            web_port: self.web_port.unwrap_or(DEFAULT_WEB_PORT),
            host,
        }
    }

    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.endpoint().host)
    }
}

/// Where a printer's services are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub moonraker_port: u16,
    pub web_port: u16,
}

impl Endpoint {
    pub fn websocket_url(&self) -> String {
        format!(
            "ws://{}/websocket",
            host_port(&self.host, self.moonraker_port, 80)
        )
    }

    /// Base that relative webcam URLs resolve against, without a trailing slash.
    pub fn web_base(&self) -> String {
        format!("http://{}", host_port(&self.host, self.web_port, 80))
    }
}

fn host_port(host: &str, port: u16, default: u16) -> String {
    let host = if host.contains(':') {
        format!("[{host}]") // IPv6 literal
    } else {
        host.to_owned()
    };
    if port == default {
        host
    } else {
        format!("{host}:{port}")
    }
}

/// Strips a scheme, path and port from what the user typed.
fn split_host(input: &str) -> (String, Option<u16>) {
    let s = input.trim();
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    let s = s.split('/').next().unwrap_or(s);
    if let Some(rest) = s.strip_prefix('[') {
        // [v6]:port
        if let Some((addr, tail)) = rest.split_once(']') {
            let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
            return (addr.to_owned(), port);
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => match p.parse() {
            Ok(port) => (h.to_owned(), Some(port)),
            Err(_) => (s.to_owned(), None),
        },
        _ => (s.to_owned(), None),
    }
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("printwall").join("config.toml")
}

pub const EXAMPLE: &str = r#"# PrintWall printers. One [[printer]] block per printer.
#
# [[printer]]
# name = "Voron"                 # optional, defaults to the host
# host = "voron.local"           # a port here is Moonraker's port (default 7125)
# web_port = 80                  # where relative camera URLs are served (default 80)
# hidden_cameras = ["gui"]       # Moonraker webcam names to leave out
"#;

pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_forms() {
        let e = PrinterConfig::from_host("10.10.10.104").endpoint();
        assert_eq!(e.host, "10.10.10.104");
        assert_eq!(e.moonraker_port, 7125);
        assert_eq!(e.websocket_url(), "ws://10.10.10.104:7125/websocket");
        assert_eq!(e.web_base(), "http://10.10.10.104");

        let e = PrinterConfig::from_host("http://voron.local:80/").endpoint();
        assert_eq!((e.host.as_str(), e.moonraker_port), ("voron.local", 80));
        assert_eq!(e.websocket_url(), "ws://voron.local/websocket");

        let e = PrinterConfig::from_host("[fe80::1]:7126").endpoint();
        assert_eq!((e.host.as_str(), e.moonraker_port), ("fe80::1", 7126));
        assert_eq!(e.web_base(), "http://[fe80::1]");
    }

    #[test]
    fn explicit_port_wins() {
        let mut p = PrinterConfig::from_host("a.local:7200");
        p.moonraker_port = Some(7300);
        p.web_port = Some(8080);
        let e = p.endpoint();
        assert_eq!(e.moonraker_port, 7300);
        assert_eq!(e.web_base(), "http://a.local:8080");
    }

    #[test]
    fn parses_toml_and_example() {
        let c = parse(
            r#"
            [[printer]]
            name = "U1"
            host = "10.10.10.104"
            hidden_cameras = ["gui"]

            [[printer]]
            host = "voron.local"
            "#,
        )
        .unwrap();
        assert_eq!(c.printers.len(), 2);
        assert_eq!(c.printers[0].display_name(), "U1");
        assert_eq!(c.printers[1].display_name(), "voron.local");
        assert_eq!(parse(EXAMPLE).unwrap(), Config::default());
    }
}
