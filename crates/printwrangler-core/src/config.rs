//! The printer list and app options, read from
//! `$XDG_CONFIG_HOME/printwrangler/config.toml`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MOONRAKER_PORT: u16 = 7125;
pub const DEFAULT_WEB_PORT: u16 = 80;
/// Both Moonraker and the web interface, when a printer uses HTTPS: usually
/// nginx in front of both.
pub const DEFAULT_HTTPS_PORT: u16 = 443;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Config {
    #[serde(default)]
    pub options: Options,
    #[serde(default, rename = "printer")]
    pub printers: Vec<PrinterConfig>,
}

/// App-wide settings. Anything that can change a printer's state is off
/// until turned on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Options {
    /// Desktop notification when a print finishes.
    pub notify_finished: bool,
    /// ... pauses (e.g. a filament change or runout).
    pub notify_paused: bool,
    /// ... fails, is cancelled, or Klipper shuts down mid-print.
    pub notify_failed: bool,
    /// ... loses its connection mid-print.
    pub notify_connection_lost: bool,
    /// The console's command line, for sending G-code.
    pub console_commands: bool,
    /// Pause, resume, cancel and emergency stop.
    pub print_controls: bool,
    /// The chamber's temperature next to the nozzle's and bed's, on printers
    /// that have a sensor named for it.
    pub show_chamber: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            notify_finished: true,
            notify_paused: true,
            notify_failed: true,
            notify_connection_lost: true,
            console_commands: false,
            print_controls: false,
            show_chamber: true,
        }
    }
}

/// How to show one camera, overriding what Moonraker says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct CameraOverride {
    /// Clockwise degrees: 0, 90, 180 or 270.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_horizontal: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_vertical: Option<bool>,
}

impl CameraOverride {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

fn is_false(b: &bool) -> bool {
    !*b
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
    /// Connect with HTTPS and secure websockets. Also implied by an
    /// `https://` host.
    #[serde(default, skip_serializing_if = "is_false")]
    pub https: bool,
    /// Accept a certificate that can't be verified, e.g. self-signed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_untrusted_certificate: bool,
    /// Moonraker API key, for printers that require one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Rotation and flips per Moonraker webcam name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cameras: BTreeMap<String, CameraOverride>,
}

impl PrinterConfig {
    pub fn from_host(host: &str) -> Self {
        Self {
            name: None,
            host: host.to_owned(),
            moonraker_port: None,
            web_port: None,
            hidden_cameras: Vec::new(),
            https: false,
            allow_untrusted_certificate: false,
            api_key: None,
            cameras: BTreeMap::new(),
        }
    }

    pub fn endpoint(&self) -> Endpoint {
        let (host, port, https_scheme) = split_host(&self.host);
        let secure = self.https || https_scheme;
        Endpoint {
            moonraker_port: self.moonraker_port.or(port).unwrap_or(if secure {
                DEFAULT_HTTPS_PORT
            } else {
                DEFAULT_MOONRAKER_PORT
            }),
            web_port: self.web_port.unwrap_or(if secure {
                DEFAULT_HTTPS_PORT
            } else {
                DEFAULT_WEB_PORT
            }),
            host,
            secure,
            allow_untrusted_certificate: secure && self.allow_untrusted_certificate,
            api_key: self.api_key.clone(),
        }
    }

    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.endpoint().host)
    }
}

/// Where a printer's services are, and how to reach them. A change to any of
/// this means a new connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub moonraker_port: u16,
    pub web_port: u16,
    pub secure: bool,
    pub allow_untrusted_certificate: bool,
    pub api_key: Option<String>,
}

impl Endpoint {
    fn default_port(&self) -> u16 {
        if self.secure { 443 } else { 80 }
    }

    pub fn websocket_url(&self) -> String {
        format!(
            "{}://{}/websocket",
            if self.secure { "wss" } else { "ws" },
            host_port(&self.host, self.moonraker_port, self.default_port())
        )
    }

    /// Base that relative webcam URLs resolve against, without a trailing slash.
    pub fn web_base(&self) -> String {
        format!(
            "{}://{}",
            if self.secure { "https" } else { "http" },
            host_port(&self.host, self.web_port, self.default_port())
        )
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

/// Splits what the user typed into host and port, dropping any path, and
/// says whether it started with `https://`.
fn split_host(input: &str) -> (String, Option<u16>, bool) {
    let s = input.trim();
    let (s, https) = match s.split_once("://") {
        Some((scheme, rest)) => (rest, scheme.eq_ignore_ascii_case("https")),
        None => (s, false),
    };
    let s = s.split('/').next().unwrap_or(s);
    if let Some(rest) = s.strip_prefix('[') {
        // [v6]:port
        if let Some((addr, tail)) = rest.split_once(']') {
            let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
            return (addr.to_owned(), port, https);
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => match p.parse() {
            Ok(port) => (h.to_owned(), Some(port), https),
            Err(_) => (s.to_owned(), None, https),
        },
        _ => (s.to_owned(), None, https),
    }
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("printwrangler").join("config.toml")
}

pub const EXAMPLE: &str = r#"# PrintWrangler printers. One [[printer]] block per printer, or add them
# from the settings page.
#
# [[printer]]
# name = "Voron"                 # optional, defaults to the host
# host = "voron.local"           # a port here is Moonraker's port (default 7125)
# web_port = 80                  # where relative camera URLs are served (default 80)
# hidden_cameras = ["gui"]       # Moonraker webcam names to leave out
# https = true                   # HTTPS and secure websockets (ports default to 443)
# allow_untrusted_certificate = true  # e.g. a self-signed certificate
# api_key = "..."                # if Moonraker requires one
#
# [printer.cameras."Bed Cam"]    # overrides Moonraker's settings for one camera
# rotation = 90                  # clockwise: 0, 90, 180 or 270
# flip_horizontal = true
"#;

pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

impl PrinterConfig {
    /// Identifies the printer across restarts, e.g. for remembered view settings.
    pub fn key(&self) -> String {
        let e = self.endpoint();
        format!("{}:{}", e.host, e.moonraker_port)
    }
}

/// Trims what the settings page sent, drops empty optional values, and
/// rejects missing hosts and printers listed twice.
pub fn validate(printers: Vec<PrinterConfig>) -> Result<Vec<PrinterConfig>, String> {
    let mut out: Vec<PrinterConfig> = Vec::with_capacity(printers.len());
    for mut p in printers {
        p.host = p.host.trim().to_owned();
        if p.host.is_empty() {
            return Err("Every printer needs a host".into());
        }
        p.name = p
            .name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
        p.moonraker_port = p.moonraker_port.filter(|&port| port != 0);
        p.web_port = p.web_port.filter(|&port| port != 0);
        p.hidden_cameras.retain(|c| !c.trim().is_empty());
        p.hidden_cameras.sort();
        p.hidden_cameras.dedup();
        p.api_key = p
            .api_key
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty());
        if !p.https {
            p.allow_untrusted_certificate = false;
        }
        for (name, o) in &mut p.cameras {
            if let Some(r) = o.rotation {
                let r = r.rem_euclid(360);
                if r % 90 != 0 {
                    return Err(format!("{name}: rotation must be 0, 90, 180 or 270"));
                }
                o.rotation = (r != 0).then_some(r);
            }
        }
        p.cameras
            .retain(|name, o| !name.trim().is_empty() && !o.is_empty());
        if out.iter().any(|o| o.key() == p.key()) {
            return Err(format!("{} is listed twice", p.key()));
        }
        out.push(p);
    }
    Ok(out)
}

const HEADER: &str = "\
# PrintWrangler printers and options. PrintWrangler rewrites this file when
# you change them in its settings, so comments added here are not kept.
";

pub fn to_toml(config: &Config) -> String {
    let body = toml::to_string_pretty(config).unwrap_or_default();
    format!("{HEADER}\n{body}")
}

/// Writes the config atomically (temporary file, then rename).
pub fn save(path: &std::path::Path, config: &Config) -> Result<(), String> {
    let dir = path.parent().ok_or("config path has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, to_toml(config)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    // It may hold API keys.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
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

    #[test]
    fn validate_trims_and_rejects() {
        let mut a = PrinterConfig::from_host("  u1.local ");
        a.name = Some("  ".into());
        a.moonraker_port = Some(0);
        a.hidden_cameras = vec!["gui".into(), "".into(), "gui".into()];
        let v = validate(vec![a]).unwrap();
        assert_eq!(v[0].host, "u1.local");
        assert_eq!(v[0].name, None);
        assert_eq!(v[0].moonraker_port, None);
        assert_eq!(v[0].hidden_cameras, vec!["gui".to_string()]);

        assert!(validate(vec![PrinterConfig::from_host(" ")]).is_err());
        // Same Moonraker endpoint written two ways.
        let dup = vec![
            PrinterConfig::from_host("u1.local"),
            PrinterConfig::from_host("http://u1.local:7125"),
        ];
        assert_eq!(validate(dup).unwrap_err(), "u1.local:7125 is listed twice");
    }

    #[test]
    fn saves_and_reads_back() {
        let mut p = PrinterConfig::from_host("10.10.10.104");
        p.name = Some("U1".into());
        p.hidden_cameras = vec!["gui".into()];
        p.api_key = Some("abc".into());
        p.cameras.insert(
            "Bed Cam".into(),
            CameraOverride {
                rotation: Some(90),
                flip_horizontal: Some(true),
                flip_vertical: None,
            },
        );
        let config = Config {
            options: Options {
                print_controls: true,
                ..Options::default()
            },
            printers: vec![p, PrinterConfig::from_host("voron.local:7126")],
        };
        let text = to_toml(&config);
        assert!(text.starts_with("# PrintWrangler printers"));
        assert_eq!(parse(&text).unwrap(), config);
        assert_eq!(
            parse(&to_toml(&Config::default())).unwrap(),
            Config::default()
        );

        let dir = std::env::temp_dir().join(format!("printwrangler-test-{}", std::process::id()));
        let path = dir.join("sub").join("config.toml");
        save(&path, &config).unwrap();
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            config
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn https_and_keys() {
        let e = PrinterConfig::from_host("https://voron.example").endpoint();
        assert!(e.secure);
        assert_eq!(e.moonraker_port, 443);
        assert_eq!(e.websocket_url(), "wss://voron.example/websocket");
        assert_eq!(e.web_base(), "https://voron.example");

        let mut p = PrinterConfig::from_host("10.0.0.5:7130");
        p.https = true;
        p.allow_untrusted_certificate = true;
        let e = p.endpoint();
        assert_eq!(e.websocket_url(), "wss://10.0.0.5:7130/websocket");
        assert_eq!(e.web_base(), "https://10.0.0.5");
        assert!(e.allow_untrusted_certificate);

        // Untrusted certificates only mean something with HTTPS.
        let mut p = PrinterConfig::from_host("10.0.0.5");
        p.allow_untrusted_certificate = true;
        p.api_key = Some("  ".into());
        let v = validate(vec![p]).unwrap();
        assert!(!v[0].allow_untrusted_certificate);
        assert_eq!(v[0].api_key, None);

        // A key change is an endpoint change, so the printer reconnects.
        let a = PrinterConfig::from_host("10.0.0.5");
        let mut b = a.clone();
        b.api_key = Some("k".into());
        assert_ne!(a.endpoint(), b.endpoint());
        assert_eq!(a.key(), b.key());
    }

    #[test]
    fn camera_overrides_are_normalised() {
        let mut p = PrinterConfig::from_host("u1.local");
        p.cameras.insert(
            "a".into(),
            CameraOverride {
                rotation: Some(-90),
                ..Default::default()
            },
        );
        p.cameras.insert(
            "b".into(),
            CameraOverride {
                rotation: Some(360),
                ..Default::default()
            },
        );
        let v = validate(vec![p]).unwrap();
        assert_eq!(v[0].cameras["a"].rotation, Some(270));
        assert!(!v[0].cameras.contains_key("b")); // nothing left to override

        let mut p = PrinterConfig::from_host("u1.local");
        p.cameras.insert(
            "a".into(),
            CameraOverride {
                rotation: Some(45),
                ..Default::default()
            },
        );
        assert!(validate(vec![p]).is_err());
    }

    #[test]
    fn options_default_to_safe() {
        let o = parse("").unwrap().options;
        assert!(o.notify_finished && o.notify_failed);
        assert!(!o.console_commands && !o.print_controls);
        let o = parse("[options]\nprint_controls = true\n").unwrap().options;
        assert!(o.print_controls && o.notify_paused);
    }
}
