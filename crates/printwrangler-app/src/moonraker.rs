//! One thread per printer, holding a Moonraker websocket open: webcams,
//! subscribed printer objects, Klippy state, the G-code console and the
//! Spoolman spool, reconnecting with backoff. Requests from the UI (G-code
//! and print controls) go out over the same connection.

use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use printwrangler_core::camera::Webcam;
use printwrangler_core::config::Endpoint;
use printwrangler_core::filament::Spool;
use printwrangler_core::status::subscribe_objects;
use serde_json::{Value, json};
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::runtime::Event;

/// Console lines fetched from Moonraker's G-code store on connecting.
const HISTORY_LINES: u32 = 300;
/// How often the active spool's remaining filament is fetched again.
const SPOOL_REFRESH: Duration = Duration::from_secs(60);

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
    /// Moonraker's stored console: (unix time, was a command, text), oldest first.
    ConsoleHistory(Vec<(f64, bool, String)>),
    ConsoleLine {
        time: f64,
        command: bool,
        text: String,
    },
    /// The active Spoolman spool, if Spoolman is set up and one is active.
    Spool(Option<Spool>),
    /// A request finished, successfully when `error` is None.
    Done {
        request: Request,
        error: Option<String>,
    },
}

/// What the UI can ask a printer to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Gcode(String),
    Pause,
    Resume,
    Cancel,
    EmergencyStop,
}

impl Request {
    fn method(&self) -> (&'static str, Value) {
        match self {
            Request::Gcode(script) => ("printer.gcode.script", json!({"script": script})),
            Request::Pause => ("printer.print.pause", json!({})),
            Request::Resume => ("printer.print.resume", json!({})),
            Request::Cancel => ("printer.print.cancel", json!({})),
            Request::EmergencyStop => ("printer.emergency_stop", json!({})),
        }
    }

    /// For messages: "pause", "send G-code" ...
    pub fn verb(&self) -> &'static str {
        match self {
            Request::Gcode(_) => "send G-code to",
            Request::Pause => "pause",
            Request::Resume => "resume",
            Request::Cancel => "cancel the print on",
            Request::EmergencyStop => "emergency stop",
        }
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Runs until `stop` is set or the runtime goes away. Requests sent on the
/// returned channel go to the printer while connected, and are refused while not.
pub fn spawn(
    id: u64,
    endpoint: Endpoint,
    events: Sender<Event>,
    stop: Arc<AtomicBool>,
) -> Sender<Request> {
    let (requests_tx, requests) = mpsc::channel::<Request>();
    let _ = thread::Builder::new()
        .name(format!("moonraker-{id}"))
        .spawn(move || {
            let send =
                |u| !stop.load(Ordering::Relaxed) && events.send(Event::Printer(id, u)).is_ok();
            // Anything asked for while disconnected is refused, never sent late.
            let refuse_queued = || {
                while let Ok(request) = requests.try_recv() {
                    send(Update::Done {
                        request,
                        error: Some("not connected".into()),
                    });
                }
            };
            let mut backoff = Duration::from_secs(1);
            loop {
                refuse_queued();
                if !send(Update::Connecting) {
                    return;
                }
                let started = Instant::now();
                match session(&endpoint, &send, &stop, &requests) {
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
                    refuse_queued();
                    thread::sleep(Duration::from_millis(200));
                }
                backoff = (backoff * 2).min(Duration::from_secs(15));
            }
        });
    requests_tx
}

#[derive(Clone)]
enum Call {
    Identify,
    ServerInfo,
    Webcams,
    ObjectsList,
    Subscribe,
    GcodeStore,
    SpoolId,
    SpoolFetch,
    Request(Request),
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

struct Rpc {
    next_id: u64,
    pending: HashMap<u64, Call>,
}

impl Rpc {
    fn call(
        &mut self,
        ws: &mut Socket,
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

fn tcp(ws: &Socket) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    }
}

/// Opens the websocket, over TLS when the endpoint is secure, with the API
/// key (if any) in the upgrade request.
pub fn connect(endpoint: &Endpoint) -> Result<Socket, String> {
    let addr = (endpoint.host.as_str(), endpoint.moonraker_port)
        .to_socket_addrs()
        .map_err(|e| format!("can't resolve {}: {e}", endpoint.host))?
        .next()
        .ok_or_else(|| format!("no address for {}", endpoint.host))?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .map_err(|e| format!("{addr}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut request = endpoint
        .websocket_url()
        .into_client_request()
        .map_err(|e| e.to_string())?;
    if let Some(key) = &endpoint.api_key
        && let Ok(value) = key.parse()
    {
        request.headers_mut().insert("X-Api-Key", value);
    }
    let connector = endpoint.secure.then(|| {
        tungstenite::Connector::Rustls(crate::tls::client_config(
            endpoint.allow_untrusted_certificate,
        ))
    });
    let (ws, _) = tungstenite::client_tls_with_config(request, stream, None, connector)
        .map_err(|e| describe_connect_error(&e, endpoint))?;
    Ok(ws)
}

fn describe_connect_error(
    e: &tungstenite::HandshakeError<tungstenite::ClientHandshake<MaybeTlsStream<TcpStream>>>,
    endpoint: &Endpoint,
) -> String {
    let text = e.to_string();
    if let tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response)) = e
        && matches!(response.status().as_u16(), 401 | 403)
    {
        return if endpoint.api_key.is_some() {
            "Moonraker rejected the API key".into()
        } else {
            "Moonraker requires an API key".into()
        };
    }
    if text.contains("certificate") || text.contains("UnknownIssuer") {
        return format!("{text} (allow untrusted certificates for a self-signed one)");
    }
    text
}

fn error_text(msg: &Value) -> String {
    msg["error"]["message"]
        .as_str()
        .unwrap_or("failed")
        .trim()
        .to_owned()
}

/// Runs until the connection fails (`Err`), or until stopped or the runtime
/// goes away (`Ok`).
fn session(
    endpoint: &Endpoint,
    send: &dyn Fn(Update) -> bool,
    stop: &AtomicBool,
    requests: &Receiver<Request>,
) -> Result<(), String> {
    let mut ws = connect(endpoint)?;
    // Short reads from here on, so the loop can run timers and requests.
    if let Some(s) = tcp(&ws) {
        let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    }
    if !send(Update::Online) {
        return Ok(());
    }

    let mut rpc = Rpc {
        next_id: 0,
        pending: HashMap::new(),
    };
    let mut identify = json!({
        "client_name": "PrintWrangler",
        "version": env!("CARGO_PKG_VERSION"),
        "type": "other",
        "url": "org.printwrangler.PrintWrangler",
    });
    if let Some(key) = &endpoint.api_key {
        identify["api_key"] = json!(key);
    }
    rpc.call(
        &mut ws,
        "server.connection.identify",
        identify,
        Call::Identify,
    )?;
    rpc.call(&mut ws, "server.info", json!({}), Call::ServerInfo)?;
    rpc.call(&mut ws, "server.webcams.list", json!({}), Call::Webcams)?;
    rpc.call(
        &mut ws,
        "server.gcode_store",
        json!({"count": HISTORY_LINES}),
        Call::GcodeStore,
    )?;
    // Set while Klippy isn't ready: when to ask server.info again.
    let mut poll_info: Option<Instant> = None;
    let mut spoolman = false;
    let mut spool_id: Option<u64> = None;
    let mut refresh_spool: Option<Instant> = None;

    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = ws.close(None);
            let _ = ws.flush();
            return Ok(());
        }
        while let Ok(request) = requests.try_recv() {
            if let Request::Gcode(script) = &request
                && !send(Update::ConsoleLine {
                    time: now(),
                    command: true,
                    text: script.clone(),
                })
            {
                return Ok(());
            }
            let (method, params) = request.method();
            rpc.call(&mut ws, method, params, Call::Request(request))?;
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
                        match kind {
                            // Usually Klippy not being ready yet.
                            Call::ObjectsList | Call::Subscribe | Call::ServerInfo => {
                                poll_info = Some(Instant::now() + Duration::from_secs(2));
                            }
                            Call::Identify => {
                                let code = msg["error"]["code"].as_i64().unwrap_or(0);
                                if matches!(code, 401 | 403) {
                                    return Err(if endpoint.api_key.is_some() {
                                        "Moonraker rejected the API key".into()
                                    } else {
                                        "Moonraker requires an API key".into()
                                    });
                                }
                            }
                            Call::Request(request) => {
                                let error = error_text(&msg);
                                if matches!(request, Request::Gcode(_))
                                    && !send(Update::ConsoleLine {
                                        time: now(),
                                        command: false,
                                        text: format!("!! {error}"),
                                    })
                                {
                                    return Ok(());
                                }
                                if !send(Update::Done {
                                    request,
                                    error: Some(error),
                                }) {
                                    return Ok(());
                                }
                            }
                            Call::SpoolFetch => {
                                // e.g. the spool was deleted in Spoolman.
                                if !send(Update::Spool(None)) {
                                    return Ok(());
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    let result = &msg["result"];
                    match kind {
                        Call::Identify => {}
                        Call::ServerInfo => {
                            let has_spoolman = result["components"]
                                .as_array()
                                .is_some_and(|c| c.iter().any(|c| c == "spoolman"));
                            if has_spoolman && !spoolman {
                                spoolman = true;
                                rpc.call(
                                    &mut ws,
                                    "server.spoolman.get_spool_id",
                                    json!({}),
                                    Call::SpoolId,
                                )?;
                            }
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
                        Call::GcodeStore => {
                            let history = result["gcode_store"]
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|e| {
                                            Some((
                                                e["time"].as_f64().unwrap_or(0.0),
                                                e["type"].as_str() == Some("command"),
                                                e["message"].as_str()?.to_owned(),
                                            ))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !send(Update::ConsoleHistory(history)) {
                                return Ok(());
                            }
                        }
                        Call::SpoolId => {
                            spool_id = result["spool_id"].as_u64();
                            refresh_spool = Some(Instant::now());
                            if spool_id.is_none() && !send(Update::Spool(None)) {
                                return Ok(());
                            }
                        }
                        Call::SpoolFetch => {
                            if !send(Update::Spool(Spool::from_spoolman(result))) {
                                return Ok(());
                            }
                        }
                        Call::Request(request) => {
                            if !send(Update::Done {
                                request,
                                error: None,
                            }) {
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
                        "notify_gcode_response" => {
                            if let Some(text) = msg["params"][0].as_str()
                                && !send(Update::ConsoleLine {
                                    time: now(),
                                    command: false,
                                    text: text.to_owned(),
                                })
                            {
                                return Ok(());
                            }
                        }
                        "notify_active_spool_set" => {
                            spool_id = msg["params"][0]["spool_id"].as_u64();
                            refresh_spool = Some(Instant::now());
                            if spool_id.is_none() && !send(Update::Spool(None)) {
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
        if let Some(id) = spool_id
            && refresh_spool.is_some_and(|t| Instant::now() >= t)
        {
            refresh_spool = Some(Instant::now() + SPOOL_REFRESH);
            rpc.call(
                &mut ws,
                "server.spoolman.proxy",
                json!({"request_method": "GET", "path": format!("/v1/spool/{id}")}),
                Call::SpoolFetch,
            )?;
        }
        // Sends any queued pong.
        match ws.flush() {
            Ok(()) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Against a fake Moonraker on localhost, so no real printer is touched.

    use super::*;
    use std::net::TcpListener;

    /// Accepts one websocket, answers calls with canned results, and reports
    /// every method it was asked for.
    fn fake_moonraker(
        script: impl Fn(&str, &Value) -> Value + Send + 'static,
    ) -> (u16, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen_tx, seen) = mpsc::channel();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let key_tx = seen_tx.clone();
            let mut ws = tungstenite::accept_hdr(
                stream,
                move |req: &tungstenite::handshake::server::Request, resp| {
                    let key = req
                        .headers()
                        .get("X-Api-Key")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let _ = key_tx.send(format!("X-Api-Key: {key}"));
                    Ok(resp)
                },
            )
            .unwrap();
            while let Ok(msg) = ws.read() {
                let Message::Text(text) = msg else { continue };
                let req: Value = serde_json::from_str(text.as_str()).unwrap();
                let method = req["method"].as_str().unwrap().to_owned();
                let _ = seen_tx.send(method.clone());
                let reply = script(&method, &req["params"]);
                let mut out = json!({"jsonrpc": "2.0", "id": req["id"]});
                if reply.get("error").is_some() {
                    out["error"] = reply["error"].clone();
                } else {
                    out["result"] = reply;
                }
                ws.send(Message::text(out.to_string())).unwrap();
                if method == "server.gcode_store" {
                    let note = json!({"jsonrpc": "2.0", "method": "notify_gcode_response",
                        "params": ["!! Move out of range"]});
                    ws.send(Message::text(note.to_string())).unwrap();
                }
            }
        });
        (port, seen)
    }

    fn endpoint(port: u16) -> Endpoint {
        Endpoint {
            host: "127.0.0.1".into(),
            moonraker_port: port,
            web_port: 80,
            secure: false,
            allow_untrusted_certificate: false,
            api_key: Some("secret".into()),
        }
    }

    fn updates(rx: &Receiver<Event>, until: impl Fn(&Update) -> bool) -> Vec<Update> {
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Event::Printer(_, u)) = rx.recv_timeout(Duration::from_millis(100)) {
                let done = until(&u);
                out.push(u);
                if done {
                    return out;
                }
            }
        }
        panic!("timed out; got {out:?}");
    }

    #[test]
    fn requests_console_and_spoolman() {
        let (port, seen) = fake_moonraker(|method, params| match method {
            "server.info" => json!({"klippy_state": "ready", "components": ["spoolman"]}),
            "server.webcams.list" => json!({"webcams": []}),
            "printer.objects.list" => json!({"objects": ["print_stats", "mmu"]}),
            "printer.objects.subscribe" => {
                json!({"status": {"print_stats": {"state": "printing"}}})
            }
            "server.gcode_store" => json!({"gcode_store": [
                {"message": "G28", "time": 1.0, "type": "command"},
                {"message": "// homed", "time": 2.0, "type": "response"}]}),
            "server.spoolman.get_spool_id" => json!({"spool_id": 4}),
            "server.spoolman.proxy" => {
                assert_eq!(params["path"], "/v1/spool/4");
                json!({"id": 4, "remaining_weight": 800.0, "filament": {"name": "Blue"}})
            }
            "printer.print.pause" => json!("ok"),
            "printer.gcode.script" => {
                json!({"error": {"code": 400, "message": "Unknown command:\"FOO\""}})
            }
            _ => json!({}),
        });
        let (events, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = spawn(1, endpoint(port), events, stop.clone());

        let got = updates(&rx, |u| matches!(u, Update::Spool(Some(_))));
        assert!(
            got.iter()
                .any(|u| matches!(u, Update::ConsoleHistory(h) if h.len() == 2 && h[0].1))
        );
        assert!(got.iter().any(
            |u| matches!(u, Update::ConsoleLine { text, .. } if text == "!! Move out of range")
        ));

        requests.send(Request::Pause).unwrap();
        let got = updates(&rx, |u| matches!(u, Update::Done { .. }));
        assert!(matches!(
            got.last(),
            Some(Update::Done {
                request: Request::Pause,
                error: None
            })
        ));

        requests.send(Request::Gcode("FOO".into())).unwrap();
        let got = updates(&rx, |u| matches!(u, Update::Done { .. }));
        assert!(got.iter().any(
            |u| matches!(u, Update::ConsoleLine { command: true, text, .. } if text == "FOO")
        ));
        assert!(got.iter().any(|u| matches!(u, Update::ConsoleLine { command: false, text, .. } if text.starts_with("!! Unknown command"))));
        assert!(
            matches!(got.last(), Some(Update::Done { error: Some(e), .. }) if e.starts_with("Unknown command"))
        );

        stop.store(true, Ordering::Relaxed);
        let methods: Vec<String> = seen.try_iter().collect();
        assert_eq!(methods[0], "X-Api-Key: secret");
        assert_eq!(methods[1], "server.connection.identify");
        for m in [
            "printer.print.pause",
            "printer.gcode.script",
            "server.spoolman.proxy",
        ] {
            assert!(methods.iter().any(|x| x == m), "{m} not sent: {methods:?}");
        }
    }

    #[test]
    fn requests_while_offline_are_refused() {
        // Nothing listens on this port.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (events, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = spawn(1, endpoint(port), events, stop.clone());
        updates(&rx, |u| matches!(u, Update::Offline(_)));
        requests.send(Request::EmergencyStop).unwrap();
        let got = updates(&rx, |u| matches!(u, Update::Done { .. }));
        assert!(
            matches!(got.last(), Some(Update::Done { request: Request::EmergencyStop, error: Some(e) }) if e == "not connected")
        );
        stop.store(true, Ordering::Relaxed);
    }
}
