//! The runtime thread: owns every printer's state and camera workers, applies
//! events from the Moonraker, camera and discovery threads and commands from
//! QML, and publishes the whole state to QML as JSON (at most every
//! PUBLISH_EVERY). Consoles live outside it, in CONSOLES, so the console
//! panel can read new lines without the whole state being resent.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use printwrangler_core::camera::{Webcam, candidates};
use printwrangler_core::config::{self, Config, Endpoint, Options, PrinterConfig};
use printwrangler_core::console::Console;
use printwrangler_core::filament::Spool;
use printwrangler_core::notify::{Notice, Watch};
use printwrangler_core::status::PrinterStatus;
use serde_json::{Value, json};

use crate::camera::{self, CameraState, FrameSink};
use crate::discover::{self, Discovery, Found};
use crate::moonraker::{self, Request, Update};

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
    /// A desktop notification.
    fn notify(&self, notice: &Notice);
}

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();

/// Each printer's console, by printer key.
fn consoles() -> &'static Mutex<HashMap<String, Console>> {
    static CONSOLES: OnceLock<Mutex<HashMap<String, Console>>> = OnceLock::new();
    CONSOLES.get_or_init(Default::default)
}

fn with_console<T>(key: &str, f: impl FnOnce(&mut Console) -> T) -> T {
    let mut all = consoles().lock().unwrap_or_else(|e| e.into_inner());
    f(all.entry(key.to_owned()).or_default())
}

/// The console lines QML hasn't got yet, as JSON (see `console::Since`).
pub fn console_since(key: &str, generation: u64, seq: u64) -> String {
    let since = with_console(key, |c| c.since(generation, seq));
    serde_json::to_string(&since).unwrap_or_default()
}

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
    requests: Sender<Request>,
    watch: Watch,
    spool: Option<Spool>,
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

pub fn start(config: Config, source: Source, frames: FrameSink, sink: Box<dyn UiSink>) {
    let (events, rx) = mpsc::channel();
    let _ = EVENTS.set(events.clone());
    let mut runtime = Runtime::new(source, frames, events);
    runtime.options = config.options;
    runtime.set_printers(config.printers);
    let _ = thread::Builder::new()
        .name("runtime".into())
        .spawn(move || runtime.run(rx, sink));
}

struct Runtime {
    printers: Vec<Printer>,
    next_id: u64,
    source: Source,
    options: Options,
    save_error: String,
    frames: FrameSink,
    events: Sender<Event>,
    discovery: Option<Discovery>,
    discovered: Vec<Found>,
    /// Desktop notifications waiting to be shown, if their kind is turned on.
    notices: Vec<Notice>,
    /// Shown whatever the options say (the test button).
    forced_notices: Vec<Notice>,
    /// A short message for the window, e.g. the result of a print control.
    toast: Toast,
}

#[derive(Default, serde::Serialize)]
struct Toast {
    /// Bumped for each new message, so QML shows repeats too.
    seq: u64,
    text: String,
    error: bool,
}

impl Runtime {
    fn new(source: Source, frames: FrameSink, events: Sender<Event>) -> Self {
        Self {
            printers: Vec::new(),
            next_id: 1,
            source,
            options: Options::default(),
            save_error: String::new(),
            frames,
            events,
            discovery: None,
            discovered: Vec::new(),
            notices: Vec::new(),
            forced_notices: Vec::new(),
            toast: Toast::default(),
        }
    }

    fn toast(&mut self, text: String, error: bool) {
        self.toast = Toast {
            seq: self.toast.seq + 1,
            text,
            error,
        };
    }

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
            let now = Instant::now();
            for p in &mut self.printers {
                if p.connection == "offline"
                    && let Some(n) = p.watch.check_lost(&p.config.display_name(), &p.error, now)
                {
                    self.notices.push(n);
                }
            }
            for n in self.notices.drain(..) {
                if n.kind.enabled(&self.options) {
                    sink.notify(&n);
                }
            }
            for n in self.forced_notices.drain(..) {
                sink.notify(&n);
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
                let key = p.config.key();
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
                        p.watch.offline(Instant::now());
                    }
                    Update::Status { value, reset } => {
                        if reset {
                            p.status.clear();
                        }
                        p.status.apply(&value);
                        p.has_status = true;
                        let s = p.status.summary();
                        if let Some(n) = p.watch.status(
                            &p.config.display_name(),
                            &s.state,
                            &s.filename,
                            &s.message,
                        ) {
                            self.notices.push(n);
                        }
                    }
                    Update::Webcams(cams) => {
                        p.webcams = cams;
                        self.update_cameras(index);
                    }
                    Update::ConsoleHistory(history) => with_console(&key, |c| c.replace(history)),
                    Update::ConsoleLine {
                        time,
                        command,
                        text,
                    } => with_console(&key, |c| c.push(time, command, text)),
                    Update::Spool(spool) => p.spool = spool,
                    Update::Done { request, error } => {
                        let name = p.config.display_name();
                        // A failed G-code already shows in the console.
                        if let Some(e) = error {
                            if !matches!(request, Request::Gcode(_)) || e == "not connected" {
                                self.toast(
                                    format!("Couldn't {} {name}: {e}", request.verb()),
                                    true,
                                );
                            }
                        } else if !matches!(request, Request::Gcode(_)) {
                            let done = match request {
                                Request::Pause => "Paused",
                                Request::Resume => "Resumed",
                                Request::Cancel => "Cancelled the print on",
                                Request::EmergencyStop => "Emergency stopped",
                                Request::Gcode(_) => "",
                            };
                            self.toast(format!("{done} {name}"), false);
                        }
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
            "setOptions" => {
                match serde_json::from_value::<Options>(cmd["options"].clone()) {
                    Ok(options) => {
                        self.options = options;
                        self.save();
                    }
                    Err(e) => self.save_error = e.to_string(),
                }
                true
            }
            "testNotification" => {
                self.forced_notices.push(Notice {
                    kind: printwrangler_core::notify::Kind::Finished,
                    title: "PrintWrangler".into(),
                    body: "Notifications work. Click this one to bring the window forward.".into(),
                });
                false
            }
            "control" => {
                let request = match cmd["action"].as_str().unwrap_or("") {
                    "pause" => Request::Pause,
                    "resume" => Request::Resume,
                    "cancel" => Request::Cancel,
                    "estop" => Request::EmergencyStop,
                    _ => return false,
                };
                if !self.options.print_controls {
                    self.toast("Print controls are turned off in Settings".into(), true);
                    return true;
                }
                self.request(cmd["key"].as_str().unwrap_or(""), request)
            }
            "gcode" => {
                let script = cmd["script"].as_str().unwrap_or("").trim().to_owned();
                if script.is_empty() {
                    return false;
                }
                if !self.options.console_commands {
                    self.toast("Console commands are turned off in Settings".into(), true);
                    return true;
                }
                self.request(cmd["key"].as_str().unwrap_or(""), Request::Gcode(script))
            }
            "console" => {
                let key = cmd["key"].as_str().unwrap_or("");
                let open = cmd["open"].as_bool().unwrap_or(false);
                with_console(key, |c| c.set_open(open));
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

    /// Sends a request to the printer with this key. True when the state changed.
    fn request(&mut self, key: &str, request: Request) -> bool {
        let Some(p) = self.printers.iter().find(|p| p.config.key() == key) else {
            return false;
        };
        if p.requests.send(request.clone()).is_err() {
            let name = p.config.display_name();
            self.toast(format!("Couldn't {} {name}", request.verb()), true);
            return true;
        }
        false
    }

    fn save(&mut self) {
        self.save_error.clear();
        if !self.source.persist {
            return;
        }
        let config = Config {
            options: self.options.clone(),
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
            let requests =
                moonraker::spawn(id, endpoint.clone(), self.events.clone(), stop.clone());
            self.printers.push(Printer {
                id,
                config,
                endpoint,
                stop,
                requests,
                watch: Watch::default(),
                spool: None,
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
                p.endpoint.allow_untrusted_certificate,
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
                        let o = p.config.cameras.get(&c.webcam.name);
                        let rotation = o
                            .and_then(|o| o.rotation)
                            .unwrap_or(c.webcam.rotation)
                            .rem_euclid(360);
                        let rotation = rotation - rotation % 90;
                        let aspect = if rotation % 180 == 90 {
                            1.0 / c.webcam.aspect()
                        } else {
                            c.webcam.aspect()
                        };
                        json!({
                            "id": c.id,
                            "name": c.webcam.name,
                            "aspect": aspect,
                            "secondary": c.webcam.is_secondary(),
                            "flipH": o.and_then(|o| o.flip_horizontal).unwrap_or(c.webcam.flip_horizontal),
                            "flipV": o.and_then(|o| o.flip_vertical).unwrap_or(c.webcam.flip_vertical),
                            "rotation": rotation,
                            "source": c.state.source,
                            "live": c.state.live,
                            "error": c.state.error,
                        })
                    })
                    .collect();
                let key = p.config.key();
                let console = with_console(&key, |c| {
                    json!({"errors": c.unseen_errors(), "generation": c.generation(), "seq": c.last_seq()})
                });
                json!({
                    "key": key,
                    "name": p.config.display_name(),
                    "host": p.endpoint.host,
                    "webUrl": p.endpoint.web_base(),
                    "connection": p.connection,
                    "error": p.error,
                    "status": if p.has_status { json!(p.status.summary()) } else { Value::Null },
                    "cameras": cameras,
                    // Moonraker's own settings, for the printer dialog.
                    "webcams": p.webcams.iter().map(|w| json!({
                        "name": w.name,
                        "rotation": w.rotation,
                        "flipH": w.flip_horizontal,
                        "flipV": w.flip_vertical,
                    })).collect::<Vec<_>>(),
                    "config": p.config,
                    "spool": p.spool,
                    "console": console,
                })
            })
            .collect();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "license": include_str!("../../../LICENSE"),
            "configPath": self.source.path.display().to_string(),
            "persist": self.source.persist,
            "saveError": self.save_error,
            "options": self.options,
            "toast": self.toast,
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
        Runtime::new(
            Source { path, persist },
            Arc::new(|_, _, _, _, _| {}),
            events,
        )
    }

    fn command(rt: &mut Runtime, cmd: Value) -> bool {
        rt.handle(Event::Command(cmd.to_string()))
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

    #[test]
    fn controls_are_off_until_turned_on() {
        let dir = std::env::temp_dir().join(format!("printwrangler-opts-{}", std::process::id()));
        let path = dir.join("config.toml");
        let (events, rx) = mpsc::channel();
        let mut rt = Runtime::new(
            Source {
                path: path.clone(),
                persist: true,
            },
            Arc::new(|_, _, _, _, _| {}),
            events,
        );
        set(&mut rt, json!([{"host": "ctl.invalid"}]));
        let key = "ctl.invalid:7125";

        assert!(command(
            &mut rt,
            json!({"type": "control", "key": key, "action": "pause"})
        ));
        assert_eq!(rt.toast.text, "Print controls are turned off in Settings");
        assert!(rt.toast.error);
        command(
            &mut rt,
            json!({"type": "gcode", "key": key, "script": "G28"}),
        );
        assert_eq!(rt.toast.text, "Console commands are turned off in Settings");

        let mut options = serde_json::to_value(Options::default()).unwrap();
        options["print_controls"] = json!(true);
        command(&mut rt, json!({"type": "setOptions", "options": options}));
        assert!(rt.options.print_controls && !rt.options.console_commands);
        let saved = config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.options.print_controls);
        assert_eq!(saved.printers.len(), 1);

        // Turned on, the request passes the gate and reaches the printer's
        // connection, which refuses it since the printer can't be reached.
        command(
            &mut rt,
            json!({"type": "control", "key": key, "action": "estop"}),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < deadline, "no reply to the request");
            if let Ok(Event::Printer(_, Update::Done { request, error })) =
                rx.recv_timeout(Duration::from_millis(100))
            {
                assert_eq!(request, Request::EmergencyStop);
                assert_eq!(error.as_deref(), Some("not connected"));
                break;
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn notifications_and_results() {
        let mut rt = runtime(std::env::temp_dir().join("unused.toml"), false);
        set(&mut rt, json!([{"host": "n.invalid", "name": "Voron"}]));
        let id = rt.printers[0].id;
        let status = |state: &str| {
            Event::Printer(
                id,
                Update::Status {
                    value: json!({"webhooks": {"state": "ready"},
                        "print_stats": {"state": state, "filename": "clip.gcode"}}),
                    reset: false,
                },
            )
        };
        rt.handle(status("printing"));
        assert!(rt.notices.is_empty());
        rt.handle(status("complete"));
        assert_eq!(rt.notices.len(), 1);
        assert_eq!(rt.notices[0].title, "Voron finished printing");

        rt.handle(Event::Printer(
            id,
            Update::Done {
                request: Request::Pause,
                error: Some("Not printing".into()),
            },
        ));
        assert_eq!(rt.toast.text, "Couldn't pause Voron: Not printing");
        rt.handle(Event::Printer(
            id,
            Update::Done {
                request: Request::Resume,
                error: None,
            },
        ));
        assert_eq!(rt.toast.text, "Resumed Voron");
        assert!(!rt.toast.error);
    }

    #[test]
    fn consoles_and_overrides_reach_the_snapshot() {
        let mut rt = runtime(std::env::temp_dir().join("unused.toml"), false);
        set(
            &mut rt,
            json!([{"host": "c.invalid", "cameras": {"bed": {"rotation": 90, "flip_horizontal": true}}}]),
        );
        let id = rt.printers[0].id;
        let key = rt.printers[0].config.key();
        rt.handle(Event::Printer(
            id,
            Update::ConsoleHistory(vec![(1.0, true, "G28".into())]),
        ));
        rt.handle(Event::Printer(
            id,
            Update::ConsoleLine {
                time: 2.0,
                command: false,
                text: "!! Lost communication".into(),
            },
        ));
        let cams: Vec<Webcam> = serde_json::from_value(json!([
            {"name": "bed", "service": "mjpegstreamer", "stream_url": "/webcam/?action=stream",
             "aspect_ratio": "16:9", "rotation": 0}
        ]))
        .unwrap();
        rt.handle(Event::Printer(id, Update::Webcams(cams)));

        let state: Value = serde_json::from_str(&rt.snapshot()).unwrap();
        let p = &state["printers"][0];
        assert_eq!(p["console"]["errors"], 1);
        assert_eq!(p["cameras"][0]["rotation"], 90);
        assert_eq!(p["cameras"][0]["flipH"], true);
        assert!((p["cameras"][0]["aspect"].as_f64().unwrap() - 9.0 / 16.0).abs() < 1e-9);
        assert_eq!(p["webcams"][0]["rotation"], 0); // Moonraker's own value

        let since: Value = serde_json::from_str(&console_since(&key, 0, 0)).unwrap();
        assert_eq!(since["reset"], true);
        assert_eq!(since["lines"].as_array().unwrap().len(), 2);
        assert_eq!(since["lines"][1]["kind"], "error");
        command(
            &mut rt,
            json!({"type": "console", "key": key, "open": true}),
        );
        let state: Value = serde_json::from_str(&rt.snapshot()).unwrap();
        assert_eq!(state["printers"][0]["console"]["errors"], 0);
    }
}
