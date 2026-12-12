//! One thread per printer, holding a Moonraker websocket open: webcams,
//! subscribed printer objects and Klippy state, reconnecting with backoff.

use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use printwrangler_core::camera::Webcam;
use printwrangler_core::config::Endpoint;
use printwrangler_core::status::subscribe_objects;
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::runtime::Event;

#[derive(Debug)]
pub enum Update {
    Connecting,
    Online,
    Offline(String),
    Webcams(Vec<Webcam>),
    /// `reset` drops everything known first (a fresh subscription).
    Status {
        value: Value,
        reset: bool,
    },
}

/// Runs until `stop` is set or the runtime goes away.
pub fn spawn(id: u64, endpoint: Endpoint, events: Sender<Event>, stop: Arc<AtomicBool>) {
    let _ = thread::Builder::new()
        .name(format!("moonraker-{id}"))
        .spawn(move || {
            let send =
                |u| !stop.load(Ordering::Relaxed) && events.send(Event::Printer(id, u)).is_ok();
            let mut backoff = Duration::from_secs(1);
            loop {
                if !send(Update::Connecting) {
                    return;
                }
                let started = Instant::now();
                match session(&endpoint, &send, &stop) {
                    Ok(()) => return,
                    Err(e) => {
                        if !send(Update::Offline(e)) {
                            return;
                        }
                    }
                }
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_secs(1);
                }
                // Sleep in steps so a removed printer's thread ends promptly.
                let until = Instant::now() + backoff;
                while Instant::now() < until {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                backoff = (backoff * 2).min(Duration::from_secs(15));
            }
        });
}

#[derive(Clone, Copy)]
enum Call {
    ServerInfo,
    Webcams,
    ObjectsList,
    Subscribe,
}

struct Rpc {
    next_id: u64,
    pending: HashMap<u64, Call>,
}

impl Rpc {
    fn call(
        &mut self,
        ws: &mut WebSocket<TcpStream>,
        method: &str,
        params: Value,
        kind: Call,
    ) -> Result<(), String> {
        self.next_id += 1;
        self.pending.insert(self.next_id, kind);
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params, "id": self.next_id});
        ws.send(Message::text(msg.to_string()))
            .map_err(|e| e.to_string())
    }
}

/// Runs until the connection fails (`Err`), or until stopped or the runtime
/// goes away (`Ok`).
fn session(
    endpoint: &Endpoint,
    send: &dyn Fn(Update) -> bool,
    stop: &AtomicBool,
) -> Result<(), String> {
    let addr = (endpoint.host.as_str(), endpoint.moonraker_port)
        .to_socket_addrs()
        .map_err(|e| format!("can't resolve {}: {e}", endpoint.host))?
        .next()
        .ok_or_else(|| format!("no address for {}", endpoint.host))?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .map_err(|e| format!("{addr}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let (mut ws, _) =
        tungstenite::client(endpoint.websocket_url(), stream).map_err(|e| e.to_string())?;
    // Short reads from here on, so the loop can run timers.
    let _ = ws
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(500)));
    if !send(Update::Online) {
        return Ok(());
    }

    let mut rpc = Rpc {
        next_id: 0,
        pending: HashMap::new(),
    };
    rpc.call(&mut ws, "server.info", json!({}), Call::ServerInfo)?;
    rpc.call(&mut ws, "server.webcams.list", json!({}), Call::Webcams)?;
    // Set while Klippy isn't ready: when to ask server.info again.
    let mut poll_info: Option<Instant> = None;

    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = ws.close(None);
            let _ = ws.flush();
            return Ok(());
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                let Ok(msg) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                    let Some(kind) = rpc.pending.remove(&id) else {
                        continue;
                    };
                    if msg.get("error").is_some() {
                        // Usually Klippy not being ready yet.
                        if matches!(kind, Call::ObjectsList | Call::Subscribe | Call::ServerInfo) {
                            poll_info = Some(Instant::now() + Duration::from_secs(2));
                        }
                        continue;
                    }
                    let result = &msg["result"];
                    match kind {
                        Call::ServerInfo => {
                            let state = result["klippy_state"].as_str().unwrap_or("unknown");
                            if state == "ready" {
                                rpc.call(
                                    &mut ws,
                                    "printer.objects.list",
                                    json!({}),
                                    Call::ObjectsList,
                                )?;
                            } else {
                                let value = json!({"webhooks": {"state": state,
                                    "state_message": format!("Klipper is {state}")}});
                                if !send(Update::Status { value, reset: true }) {
                                    return Ok(());
                                }
                                poll_info = Some(Instant::now() + Duration::from_secs(2));
                            }
                        }
                        Call::Webcams => {
                            let cams = result["webcams"]
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|w| serde_json::from_value(w.clone()).ok())
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !send(Update::Webcams(cams)) {
                                return Ok(());
                            }
                        }
                        Call::ObjectsList => {
                            let available: Vec<String> = result["objects"]
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|o| o.as_str().map(str::to_owned))
                                        .collect()
                                })
                                .unwrap_or_default();
                            let objects: serde_json::Map<String, Value> =
                                subscribe_objects(&available)
                                    .into_iter()
                                    .map(|o| (o, Value::Null))
                                    .collect();
                            rpc.call(
                                &mut ws,
                                "printer.objects.subscribe",
                                json!({"objects": objects}),
                                Call::Subscribe,
                            )?;
                        }
                        Call::Subscribe => {
                            let value = result["status"].clone();
                            if !send(Update::Status { value, reset: true }) {
                                return Ok(());
                            }
                        }
                    }
                } else if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    match method {
                        "notify_status_update" => {
                            let value = msg["params"][0].clone();
                            if !send(Update::Status {
                                value,
                                reset: false,
                            }) {
                                return Ok(());
                            }
                        }
                        "notify_klippy_ready" => {
                            rpc.call(
                                &mut ws,
                                "printer.objects.list",
                                json!({}),
                                Call::ObjectsList,
                            )?;
                        }
                        "notify_klippy_disconnected" => {
                            let value = json!({"webhooks": {"state": "disconnected",
                                "state_message": "Klipper is not connected to Moonraker"}});
                            if !send(Update::Status { value, reset: true }) {
                                return Ok(());
                            }
                            poll_info = Some(Instant::now() + Duration::from_secs(2));
                        }
                        "notify_webcams_changed" => {
                            rpc.call(&mut ws, "server.webcams.list", json!({}), Call::Webcams)?;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Message::Close(_)) => return Err("Moonraker closed the connection".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.to_string()),
        }

        if poll_info.is_some_and(|t| Instant::now() >= t) {
            poll_info = None;
            rpc.call(&mut ws, "server.info", json!({}), Call::ServerInfo)?;
        }
        // Sends any queued pong.
        match ws.flush() {
            Ok(()) => {}
            Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}
