mod bridge;
mod camera;
mod discover;
mod moonraker;
mod runtime;
mod tls;
mod webrtc;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use printwrangler_core::config::{self, Config, PrinterConfig};

const USAGE: &str = "\
Usage: printwrangler [OPTIONS] [HOST...]

Shows the cameras and print progress of several Klipper printers.
Printers come from HOSTs when given, otherwise from the config file.

Options:
  --config PATH    Config file (default: $XDG_CONFIG_HOME/printwrangler/config.toml)
  --probe          Don't open a window: connect for a few seconds, then print
                   each printer's state and how many frames each camera sent
  --discover       Don't open a window: list printers found on the network
  --seconds N      How long --probe and --discover run (default 8)
  -h, --help       Show this help
";

struct Args {
    config: Option<PathBuf>,
    hosts: Vec<String>,
    probe: bool,
    discover: bool,
    seconds: u64,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        config: None,
        hosts: Vec::new(),
        probe: false,
        discover: false,
        seconds: 8,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "--probe" => args.probe = true,
            "--discover" => args.discover = true,
            "--config" => args.config = Some(it.next().ok_or("--config needs a path")?.into()),
            "--seconds" => {
                args.seconds = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("--seconds needs a number")?
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            host => args.hosts.push(host.to_owned()),
        }
    }
    Ok(args)
}

/// Reads the config, writing a commented example when there is none. Hosts
/// on the command line replace its printers but keep its options.
fn load_config(args: &Args) -> Result<(Config, PathBuf), String> {
    let path = args.config.clone().unwrap_or_else(config::default_path);
    let mut config = match std::fs::read_to_string(&path) {
        Ok(text) => config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if args.hosts.is_empty() {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&path, config::EXAMPLE);
            }
            Config::default()
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !args.hosts.is_empty() {
        config.printers = args
            .hosts
            .iter()
            .map(|h| PrinterConfig::from_host(h))
            .collect();
    }
    Ok((config, path))
}

/// Runs the runtime without Qt and reports what it saw.
fn probe(config: Config, source: runtime::Source, seconds: u64) {
    #[derive(Default)]
    struct Seen {
        frames: u64,
        size: (u32, u32),
    }
    let seen: Arc<Mutex<BTreeMap<String, Seen>>> = Arc::default();
    let latest: Arc<Mutex<String>> = Arc::default();

    struct Print(Arc<Mutex<String>>);
    impl runtime::UiSink for Print {
        fn state(&self, json: String) {
            *self.0.lock().unwrap() = json;
        }
        fn notify(&self, notice: &printwrangler_core::notify::Notice) {
            println!("notification: {} - {}", notice.title, notice.body);
        }
    }

    let frames_seen = seen.clone();
    let frames: camera::FrameSink = Arc::new(move |id, w, h, _, _| {
        let mut seen = frames_seen.lock().unwrap();
        let s = seen.entry(id.to_owned()).or_default();
        s.frames += 1;
        s.size = (w, h);
    });
    let started = Instant::now();
    runtime::start(config, source, frames, Box::new(Print(latest.clone())));
    std::thread::sleep(Duration::from_secs(seconds));
    let elapsed = started.elapsed().as_secs_f64();

    let state: serde_json::Value =
        serde_json::from_str(&latest.lock().unwrap()).unwrap_or_default();
    println!(
        "{}",
        serde_json::to_string_pretty(&state).unwrap_or_default()
    );
    println!("\nFrames in {elapsed:.1} s (including connect and probe time):");
    for (id, s) in seen.lock().unwrap().iter() {
        println!(
            "  {id:<12} {:>5} frames  {:>5.1}/s  {}x{}",
            s.frames,
            s.frames as f64 / elapsed,
            s.size.0,
            s.size.1
        );
    }
}

/// Browses for printers without Qt and prints what was found.
fn discover_printers(seconds: u64) {
    let (events, rx) = std::sync::mpsc::channel();
    let _discovery = discover::start(events);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut found = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if let Ok(runtime::Event::Discovered(f)) = rx.recv_timeout(left) {
            found = f;
        }
    }
    if found.is_empty() {
        println!("No printers found in {seconds} s.");
    }
    for f in found {
        println!("{:<24} {:<22} {}", f.name, f.host, f.kind);
    }
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("printwrangler: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let (config, path) = match load_config(&args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("printwrangler: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = gstreamer::init() {
        eprintln!("printwrangler: GStreamer: {e}");
        std::process::exit(1);
    }

    if args.discover {
        discover_printers(args.seconds);
        std::process::exit(0);
    }
    let source = runtime::Source {
        path,
        persist: args.hosts.is_empty(),
    };
    if args.probe {
        probe(config, source, args.seconds);
        // Worker threads are still blocked in network reads.
        std::process::exit(0);
    }

    *bridge::PENDING.lock().unwrap() = Some((config, source));
    let code = bridge::run_app();
    std::process::exit(code);
}
