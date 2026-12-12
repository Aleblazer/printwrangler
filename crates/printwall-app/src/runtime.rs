//! The runtime thread: owns every printer's state and camera workers, applies
//! events from the Moonraker and camera threads and from QML, and publishes
//! the whole state to QML as JSON (at most every PUBLISH_EVERY).

use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use printwall_core::camera::{Webcam, candidates};
use printwall_core::config::{Endpoint, PrinterConfig};
use printwall_core::status::PrinterStatus;
use serde_json::{Value, json};

use crate::camera::{self, CameraState, FrameSink};
use crate::moonraker::{self, Update};

const PUBLISH_EVERY: Duration = Duration::from_millis(150);

pub enum Event {
    Printer(usize, Update),
    Camera(String, CameraState),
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

struct Printer {
    config: PrinterConfig,
    endpoint: Endpoint,
    connection: &'static str,
    error: String,
    status: PrinterStatus,
    has_status: bool,
    cameras: Vec<Camera>,
}

struct Camera {
    id: String,
    webcam: Webcam,
    worker: camera::Worker,
    state: CameraState,
}

pub fn start(
    printers: Vec<PrinterConfig>,
    config_path: String,
    frames: FrameSink,
    sink: Box<dyn UiSink>,
) {
    let (events, rx) = mpsc::channel();
    let _ = EVENTS.set(events.clone());
    let printers: Vec<Printer> = printers
        .into_iter()
        .map(|config| Printer {
            endpoint: config.endpoint(),
            config,
            connection: "connecting",
            error: String::new(),
            status: PrinterStatus::default(),
            has_status: false,
            cameras: Vec::new(),
        })
        .collect();
    for (i, p) in printers.iter().enumerate() {
        moonraker::spawn(i, p.endpoint.clone(), events.clone());
    }
    let mut runtime = Runtime {
        printers,
        config_path,
        frames,
        events,
    };
    let _ = thread::Builder::new()
        .name("runtime".into())
        .spawn(move || runtime.run(rx, sink));
}

struct Runtime {
    printers: Vec<Printer>,
    config_path: String,
    frames: FrameSink,
    events: Sender<Event>,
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
            Event::Printer(i, update) => {
                let Some(p) = self.printers.get_mut(i) else {
                    return false;
                };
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
                    Update::Webcams(cams) => self.set_webcams(i, cams),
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
            Event::Command(json) => {
                self.command(&json);
                false
            }
        }
    }

    fn command(&mut self, json: &str) {
        let Ok(cmd) = serde_json::from_str::<Value>(json) else {
            return;
        };
        if cmd["type"] == "viewport" {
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
        }
    }

    /// Keeps workers for unchanged webcams, restarts changed ones and stops removed ones.
    fn set_webcams(&mut self, index: usize, cams: Vec<Webcam>) {
        let p = &mut self.printers[index];
        let mut wanted: Vec<Webcam> = cams
            .into_iter()
            .filter(|c| c.enabled && !p.config.hidden_cameras.contains(&c.name))
            .collect();
        wanted.sort_by_key(Webcam::is_secondary);
        let mut old = std::mem::take(&mut p.cameras);
        for webcam in wanted {
            if let Some(pos) = old.iter().position(|c| c.webcam == webcam) {
                p.cameras.push(old.remove(pos));
                continue;
            }
            let id = format!("{index}:{}", webcam.name);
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
        // Whatever is left in `old` drops here, which stops those workers.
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
                    "name": p.config.display_name(),
                    "host": p.endpoint.host,
                    "connection": p.connection,
                    "error": p.error,
                    "status": if p.has_status { json!(p.status.summary()) } else { Value::Null },
                    "cameras": cameras,
                })
            })
            .collect();
        json!({"configPath": self.config_path, "printers": printers}).to_string()
    }
}
