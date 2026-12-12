//! The runtime thread: owns every printer's state and camera workers, applies
//! events from the Moonraker, camera and discovery threads and commands from
//! QML, and publishes the whole state to QML as JSON (at most every
//! PUBLISH_EVERY).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use printwrangler_core::camera::{Webcam, candidates};
use printwrangler_core::config::{self, Config, Endpoint, PrinterConfig};
use printwrangler_core::status::PrinterStatus;
use serde_json::{Value, json};

use crate::camera::{self, CameraState, FrameSink};
use crate::discover::{self, Discovery, Found};
use crate::moonraker::{self, Update};

const PUBLISH_EVERY: Duration = Duration::from_millis(150);

pub enum Event {
    /// From the Moonraker thread of the printer with this id.
    Printer(u64, Update),
    Camera(String, CameraState),
    Discovered(Vec<Found>),
    /// JSON from QML.
    Command(String),
}

pub trait UiSink: Send {
    fn state(&self, json: String);
}

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();

/// Sends a QML command to the runtime.
pub fn dispatch(json: &str) {
    if let Some(events) = EVENTS.get() {
        let _ = events.send(Event::Command(json.to_owned()));
    }
}

/// Where the printer list came from, and whether edits are saved.
pub struct Source {
    pub path: PathBuf,
    /// False when printers were given on the command line: edits then last
    /// until the app quits.
    pub persist: bool,
}

struct Printer {
    id: u64,
    config: PrinterConfig,
    endpoint: Endpoint,
    stop: Arc<AtomicBool>,
    connection: &'static str,
    error: String,
    status: PrinterStatus,
    has_status: bool,
    /// Everything Moonraker lists, hidden ones included, for the settings page.
    webcams: Vec<Webcam>,
    cameras: Vec<Camera>,
}

impl Drop for Printer {
    fn drop(&mut self) {
        // Ends the Moonraker thread; dropping `cameras` stops the camera workers.
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Camera {
    id: String,
    webcam: Webcam,
    worker: camera::Worker,
    state: CameraState,
}

pub fn start(
    printers: Vec<PrinterConfig>,
    source: Source,
    frames: FrameSink,
    sink: Box<dyn UiSink>,
) {
    let (events, rx) = mpsc::channel();
    let _ = EVENTS.set(events.clone());
    let mut runtime = Runtime {
        printers: Vec::new(),
        next_id: 1,
        source,
        save_error: String::new(),
        frames,
        events,
        discovery: None,
        discovered: Vec::new(),
    };
    runtime.set_printers(printers);
    let _ = thread::Builder::new()
        .name("runtime".into())
        .spawn(move || runtime.run(rx, sink));
}

struct Runtime {
    printers: Vec<Printer>,
    next_id: u64,
    source: Source,
    save_error: String,
    frames: FrameSink,
    events: Sender<Event>,
    discovery: Option<Discovery>,
    discovered: Vec<Found>,
}

impl Runtime {
    fn run(&mut self, rx: Receiver<Event>, sink: Box<dyn UiSink>) {
        sink.state(self.snapshot());
        let mut dirty = false;
        let mut last_publish = Instant::now();
        loop {
            match rx.recv_timeout(PUBLISH_EVERY) {
                Ok(event) => dirty |= self.handle(event),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if dirty && last_publish.elapsed() >= PUBLISH_EVERY {
                sink.state(self.snapshot());
                dirty = false;
                last_publish = Instant::now();
            }
        }
    }

    /// True when the state QML sees changed.
    fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Printer(id, update) => {
                let Some(index) = self.printers.iter().position(|p| p.id == id) else {
                    return false; // from a printer that was just removed
                };
                let p = &mut self.printers[index];
                match update {
                    Update::Connecting => p.connection = "connecting",
                    Update::Online => {
                        p.connection = "online";
                        p.error.clear();
                    }
                    Update::Offline(error) => {
                        p.connection = "offline";
                        p.error = error;
                        p.has_status = false;
                        p.status.clear();
                    }
                    Update::Status { value, reset } => {
                        if reset {
                            p.status.clear();
                        }
                        p.status.apply(&value);
                        p.has_status = true;
                    }
                    Update::Webcams(cams) => {
                        p.webcams = cams;
                        self.update_cameras(index);
                    }
                }
                true
            }
            Event::Camera(id, state) => {
                for p in &mut self.printers {
                    if let Some(c) = p.cameras.iter_mut().find(|c| c.id == id) {
                        if c.state != state {
                            c.state = state;
                            return true;
                        }
                        return false;
                    }
                }
                false
            }
            Event::Discovered(found) => {
                if self.discovery.is_none() {
                    return false;
                }
                self.discovered = found;
                true
            }
            Event::Command(json) => self.command(&json),
        }
    }

    fn command(&mut self, json: &str) -> bool {
        let Ok(cmd) = serde_json::from_str::<Value>(json) else {
            return false;
        };
        match cmd["type"].as_str().unwrap_or("") {
            "viewport" => {
                let id = cmd["camera"].as_str().unwrap_or("");
                let dim = |k: &str| cmd[k].as_f64().unwrap_or(0.0).max(0.0) as u32;
                if let Some(c) = self
                    .printers
                    .iter()
                    .flat_map(|p| &p.cameras)
                    .find(|c| c.id == id)
                {
                    c.worker.viewport(dim("width"), dim("height"));
                }
                false
            }
            "setPrinters" => {
                let parsed = serde_json::from_value::<Vec<PrinterConfig>>(cmd["printers"].clone())
                    .map_err(|e| e.to_string())
                    .and_then(config::validate);
                match parsed {
                    Ok(printers) => {
                        self.set_printers(printers);
                        self.save();
                    }
                    Err(e) => self.save_error = e,
                }
                true
            }
            "discover" => {
                let on = cmd["on"].as_bool().unwrap_or(false);
                if on && self.discovery.is_none() {
                    self.discovery = Some(discover::start(self.events.clone()));
                } else if !on {
                    self.discovery = None;
                    self.discovered.clear();
                }
                true
            }
            _ => false,
        }
    }

    fn save(&mut self) {
        self.save_error.clear();
        if !self.source.persist {
            return;
        }
        let config = Config {
            printers: self.printers.iter().map(|p| p.config.clone()).collect(),
        };
        if let Err(e) = config::save(&self.source.path, &config) {
            self.save_error = format!("Couldn't save: {e}");
        }
    }

    /// Applies a new printer list. Printers whose Moonraker endpoint is
    /// unchanged keep their connection and cameras; only their name and
    /// hidden cameras are updated.
    fn set_printers(&mut self, configs: Vec<PrinterConfig>) {
        let mut old = std::mem::take(&mut self.printers);
        for config in configs {
            let endpoint = config.endpoint();
            if let Some(pos) = old.iter().position(|p| p.endpoint == endpoint) {
                let mut p = old.remove(pos);
                p.config = config;
                self.printers.push(p);
                let index = self.printers.len() - 1;
                self.update_cameras(index);
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let stop = Arc::new(AtomicBool::new(false));
            moonraker::spawn(id, endpoint.clone(), self.events.clone(), stop.clone());
            self.printers.push(Printer {
                id,
                config,
                endpoint,
                stop,
                connection: "connecting",
                error: String::new(),
                status: PrinterStatus::default(),
                has_status: false,
                webcams: Vec::new(),
                cameras: Vec::new(),
            });
        }
        // Printers left in `old` drop here, stopping their threads.
    }

    /// Matches camera workers to the printer's visible webcams: keeps workers
    /// for unchanged webcams, starts new ones and stops the rest.
    fn update_cameras(&mut self, index: usize) {
        let p = &mut self.printers[index];
        let mut wanted: Vec<Webcam> = p
            .webcams
            .iter()
            .filter(|c| c.enabled && !p.config.hidden_cameras.contains(&c.name))
            .cloned()
            .collect();
        wanted.sort_by_key(Webcam::is_secondary);
        let mut old = std::mem::take(&mut p.cameras);
        for webcam in wanted {
            if let Some(pos) = old.iter().position(|c| c.webcam == webcam) {
                p.cameras.push(old.remove(pos));
                continue;
            }
            let id = format!("{}:{}", p.id, webcam.name);
            let events = self.events.clone();
            let report_id = id.clone();
            let worker = camera::spawn(
                id.clone(),
                candidates(&webcam, &p.endpoint.web_base()),
                self.frames.clone(),
                move |state| {
                    let _ = events.send(Event::Camera(report_id.clone(), state));
                },
            );
            p.cameras.push(Camera {
                id,
                webcam,
                worker,
                state: CameraState::default(),
            });
        }
    }

    fn snapshot(&self) -> String {
        let printers: Vec<Value> = self
            .printers
            .iter()
            .map(|p| {
                let cameras: Vec<Value> = p
                    .cameras
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "name": c.webcam.name,
                            "aspect": c.webcam.aspect(),
                            "secondary": c.webcam.is_secondary(),
                            "flipH": c.webcam.flip_horizontal,
                            "flipV": c.webcam.flip_vertical,
                            "rotation": c.webcam.rotation,
                            "source": c.state.source,
                            "live": c.state.live,
                            "error": c.state.error,
                        })
                    })
                    .collect();
                json!({
                    "key": p.config.key(),
                    "name": p.config.display_name(),
                    "host": p.endpoint.host,
                    "webUrl": p.endpoint.web_base(),
                    "connection": p.connection,
                    "error": p.error,
                    "status": if p.has_status { json!(p.status.summary()) } else { Value::Null },
                    "cameras": cameras,
                    "webcams": p.webcams.iter().map(|w| &w.name).collect::<Vec<_>>(),
                    "config": p.config,
                })
            })
            .collect();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "license": include_str!("../../../LICENSE"),
            "configPath": self.source.path.display().to_string(),
            "persist": self.source.persist,
            "saveError": self.save_error,
            "discovering": self.discovery.is_some(),
            "discovered": self.discovered,
            "printers": printers,
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(path: PathBuf, persist: bool) -> Runtime {
        let (events, _rx) = mpsc::channel();
        Runtime {
            printers: Vec::new(),
            next_id: 1,
            source: Source { path, persist },
            save_error: String::new(),
            frames: Arc::new(|_, _, _, _, _| {}),
            events,
            discovery: None,
            discovered: Vec::new(),
        }
    }

    fn set(rt: &mut Runtime, printers: Value) -> bool {
        rt.handle(Event::Command(
            json!({"type": "setPrinters", "printers": printers}).to_string(),
        ))
    }

    fn ids(rt: &Runtime) -> Vec<u64> {
        rt.printers.iter().map(|p| p.id).collect()
    }

    // Hosts under .invalid never resolve, so the spawned Moonraker threads
    // just fail quietly.
    #[test]
    fn edits_keep_connections_and_save() {
        let dir = std::env::temp_dir().join(format!("printwrangler-rt-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut rt = runtime(path.clone(), true);

        assert!(set(
            &mut rt,
            json!([{"host": "a.invalid"}, {"host": "b.invalid", "name": "B"}])
        ));
        assert_eq!(ids(&rt), vec![1, 2]);
        assert_eq!(rt.save_error, "");

        // Reorder and rename: same endpoints, so same printers (no reconnect).
        set(
            &mut rt,
            json!([{"host": "b.invalid", "name": "Bee"}, {"host": "a.invalid:7125"}]),
        );
        assert_eq!(ids(&rt), vec![2, 1]);
        assert_eq!(rt.printers[0].config.display_name(), "Bee");

        // A new port is a new endpoint, so a new connection.
        set(
            &mut rt,
            json!([{"host": "b.invalid", "name": "Bee"}, {"host": "a.invalid", "moonraker_port": 7200}]),
        );
        assert_eq!(ids(&rt), vec![2, 3]);

        let saved = config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.printers.len(), 2);
        assert_eq!(saved.printers[0].name.as_deref(), Some("Bee"));
        assert_eq!(saved.printers[1].moonraker_port, Some(7200));

        // Bad input is reported and changes nothing.
        set(
            &mut rt,
            json!([{"host": "b.invalid"}, {"host": "b.invalid:7125"}]),
        );
        assert_eq!(rt.save_error, "b.invalid:7125 is listed twice");
        assert_eq!(ids(&rt), vec![2, 3]);
        set(&mut rt, json!([{"host": ""}]));
        assert_eq!(rt.save_error, "Every printer needs a host");

        // Removing everything is allowed and saved.
        set(&mut rt, json!([]));
        assert!(rt.printers.is_empty());
        assert_eq!(
            config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            Config::default()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn command_line_printers_are_not_saved() {
        let path =
            std::env::temp_dir().join(format!("printwrangler-nosave-{}.toml", std::process::id()));
        let mut rt = runtime(path.clone(), false);
        set(&mut rt, json!([{"host": "a.invalid"}]));
        assert_eq!(rt.printers.len(), 1);
        assert!(!path.exists());
        let state: Value = serde_json::from_str(&rt.snapshot()).unwrap();
        assert_eq!(state["persist"], false);
        assert_eq!(state["printers"][0]["key"], "a.invalid:7125");
        assert_eq!(state["printers"][0]["config"]["host"], "a.invalid");
    }

    #[test]
    fn hidden_cameras_follow_config() {
        let mut rt = runtime(std::env::temp_dir().join("unused.toml"), false);
        set(
            &mut rt,
            json!([{"host": "u1.invalid", "hidden_cameras": ["gui"]}]),
        );
        let id = rt.printers[0].id;
        let cams: Vec<Webcam> = serde_json::from_value(json!([
            {"name": "case", "service": "webrtc-camerastreamer", "stream_url": "/webcam/webrtc",
             "snapshot_url": "/webcam/snapshot.jpg"},
            {"name": "gui", "service": "iframe", "stream_url": "/screen/", "snapshot_url": "/screen/snapshot"}
        ]))
        .unwrap();
        rt.handle(Event::Printer(id, Update::Webcams(cams)));
        let names = |rt: &Runtime| -> Vec<String> {
            rt.printers[0]
                .cameras
                .iter()
                .map(|c| c.webcam.name.clone())
                .collect()
        };
        assert_eq!(names(&rt), vec!["case"]);
        let first_id = rt.printers[0].cameras[0].id.clone();

        // Unhiding keeps the running worker for "case".
        set(&mut rt, json!([{"host": "u1.invalid"}]));
        assert_eq!(names(&rt), vec!["case", "gui"]);
        assert_eq!(rt.printers[0].cameras[0].id, first_id);

        // Events from a removed printer are ignored.
        set(&mut rt, json!([]));
        assert!(!rt.handle(Event::Printer(id, Update::Online)));
    }
}
