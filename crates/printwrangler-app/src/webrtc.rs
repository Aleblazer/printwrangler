//! WebRTC cameras: GStreamer's webrtcbin receives the video, and the
//! signalling is plain HTTP. ICE uses host candidates only, which is all a
//! printer on the same network needs; the full SDP (candidates included) is
//! exchanged once gathering is done, so no trickle messages are sent.

use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_sdp as gst_sdp;
use gstreamer_webrtc as gst_webrtc;
use gstreamer_webrtc::{WebRTCICEGatheringState, WebRTCSDPType, WebRTCSessionDescription};
use printwrangler_core::camera::{Candidate, Signaling};
use serde_json::{Value, json};

const GATHERING: Duration = Duration::from_secs(3);

/// Adds a webrtcbin to `pipeline` whose first video stream is decoded into
/// `conv`.
pub fn add_receiver(pipeline: &gst::Pipeline, conv: &gst::Element) -> Result<gst::Element, String> {
    let webrtc = gst::ElementFactory::make("webrtcbin")
        .name("webrtc")
        .property_from_str("bundle-policy", "max-bundle")
        .build()
        .map_err(|_| "GStreamer's webrtcbin isn't installed (gst-plugins-bad)".to_string())?;
    pipeline.add(&webrtc).map_err(|e| e.to_string())?;

    let pipeline_weak = pipeline.downgrade();
    let conv_weak = conv.downgrade();
    webrtc.connect_pad_added(move |_, pad| {
        if pad.direction() != gst::PadDirection::Src {
            return;
        }
        let (Some(pipeline), Some(conv)) = (pipeline_weak.upgrade(), conv_weak.upgrade()) else {
            return;
        };
        if conv.static_pad("sink").is_none_or(|p| p.is_linked()) {
            return; // only the first video stream
        }
        // decodebin picks the depayloader and decoder (vah264dec with VA-API).
        let Ok(decode) = gst::ElementFactory::make("decodebin").build() else {
            return;
        };
        let conv_weak = conv.downgrade();
        decode.connect_pad_added(move |_, pad| {
            let Some(conv) = conv_weak.upgrade() else {
                return;
            };
            let is_video = pad
                .current_caps()
                .unwrap_or_else(|| pad.query_caps(None))
                .structure(0)
                .is_some_and(|s| s.name().starts_with("video/"));
            if let Some(sink) = conv.static_pad("sink")
                && is_video
                && !sink.is_linked()
            {
                let _ = pad.link(&sink);
            }
        });
        if pipeline.add(&decode).is_ok() {
            let _ = decode.sync_state_with_parent();
            if let Some(sink) = decode.static_pad("sink") {
                let _ = pad.link(&sink);
            }
        }
    });
    Ok(webrtc)
}

/// Negotiates the stream with the camera server. The pipeline must be playing.
pub fn negotiate(
    webrtc: &gst::Element,
    agent: &ureq::Agent,
    source: &Candidate,
) -> Result<(), String> {
    match source.signaling {
        Some(Signaling::CameraStreamer) => camera_streamer(webrtc, agent, &source.url),
        Some(Signaling::OfferAnswer) => offer_answer(webrtc, agent, &source.url),
        None => Err("no WebRTC signalling for this camera".into()),
    }
}

/// camera-streamer: the server offers, we answer.
fn camera_streamer(webrtc: &gst::Element, agent: &ureq::Agent, url: &str) -> Result<(), String> {
    let reply = post(
        agent,
        url,
        "application/json",
        json!({ "type": "request" }).to_string(),
    )?;
    let reply: Value =
        serde_json::from_str(&reply).map_err(|_| "the camera's offer isn't JSON".to_string())?;
    let offer = reply["sdp"].as_str().ok_or("the camera sent no offer")?;
    set(
        webrtc,
        "set-remote-description",
        &description(WebRTCSDPType::Offer, offer)?,
    )?;
    let answer = create(webrtc, "create-answer", "answer")?;
    set(webrtc, "set-local-description", &answer)?;
    let sdp = gathered_sdp(webrtc)?;
    post(
        agent,
        url,
        "application/json",
        json!({ "type": "answer", "id": reply["id"], "sdp": sdp }).to_string(),
    )?;
    Ok(())
}

/// go2rtc and WHEP: we offer to receive H.264, the server answers.
fn offer_answer(webrtc: &gst::Element, agent: &ureq::Agent, url: &str) -> Result<(), String> {
    let caps = gst::Caps::builder("application/x-rtp")
        .field("media", "video")
        .field("encoding-name", "H264")
        .field("clock-rate", 90000i32)
        .field("payload", 96i32)
        .build();
    let _ = webrtc.emit_by_name::<gst_webrtc::WebRTCRTPTransceiver>(
        "add-transceiver",
        &[&gst_webrtc::WebRTCRTPTransceiverDirection::Recvonly, &caps],
    );
    let offer = create(webrtc, "create-offer", "offer")?;
    set(webrtc, "set-local-description", &offer)?;
    let sdp = gathered_sdp(webrtc)?;
    let reply = post(agent, url, "application/sdp", sdp)?;
    // go2rtc may answer in JSON; WHEP answers with bare SDP.
    let answer = if reply.trim_start().starts_with('{') {
        let v: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
        v["sdp"]
            .as_str()
            .ok_or("the camera sent no answer")?
            .to_owned()
    } else {
        reply
    };
    set(
        webrtc,
        "set-remote-description",
        &description(WebRTCSDPType::Answer, &answer)?,
    )
}

fn post(
    agent: &ureq::Agent,
    url: &str,
    content_type: &str,
    body: String,
) -> Result<String, String> {
    let mut response = agent
        .post(url)
        .header("Content-Type", content_type)
        .send(body)
        .map_err(|e| format!("WebRTC signalling failed: {e}"))?;
    response
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())
}

fn description(kind: WebRTCSDPType, sdp: &str) -> Result<WebRTCSessionDescription, String> {
    let message = gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes())
        .map_err(|_| "the camera sent unreadable SDP".to_string())?;
    Ok(WebRTCSessionDescription::new(kind, message))
}

/// set-local-description / set-remote-description, waiting for the result.
fn set(
    webrtc: &gst::Element,
    signal: &str,
    description: &WebRTCSessionDescription,
) -> Result<(), String> {
    let promise = gst::Promise::new();
    webrtc.emit_by_name::<()>(signal, &[description, &promise]);
    match promise.wait() {
        gst::PromiseResult::Replied => {}
        other => return Err(format!("{signal}: {other:?}")),
    }
    if let Some(reply) = promise.get_reply()
        && let Ok(error) = reply.get::<glib::Error>("error")
    {
        return Err(format!("{signal}: {error}"));
    }
    Ok(())
}

/// create-offer / create-answer.
fn create(
    webrtc: &gst::Element,
    signal: &str,
    field: &str,
) -> Result<WebRTCSessionDescription, String> {
    let promise = gst::Promise::new();
    webrtc.emit_by_name::<()>(signal, &[&None::<gst::Structure>, &promise]);
    match promise.wait() {
        gst::PromiseResult::Replied => {}
        other => return Err(format!("{signal}: {other:?}")),
    }
    let reply = promise.get_reply().ok_or(format!("{signal}: no reply"))?;
    if let Ok(error) = reply.get::<glib::Error>("error") {
        return Err(format!("{signal}: {error}"));
    }
    reply
        .get::<WebRTCSessionDescription>(field)
        .map_err(|_| format!("{signal}: no {field}"))
}

/// Our local description once ICE gathering is done (or after a few
/// seconds), with the candidates webrtcbin added to it.
fn gathered_sdp(webrtc: &gst::Element) -> Result<String, String> {
    let start = Instant::now();
    while webrtc.property::<WebRTCICEGatheringState>("ice-gathering-state")
        != WebRTCICEGatheringState::Complete
        && start.elapsed() < GATHERING
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let local = webrtc
        .property::<Option<WebRTCSessionDescription>>("local-description")
        .ok_or("no local description")?;
    local.sdp().as_text().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A one-viewer WHEP server sending a 640x360 test pattern as H.264.
    /// With `json`, it answers the way go2rtc can: `{"type":"answer","sdp":…}`.
    fn serve_one(json: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cam/whep", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut offer = vec![0; length];
            reader.read_exact(&mut offer).unwrap();

            let pipeline = gst::parse::launch(
                "videotestsrc is-live=true pattern=ball ! video/x-raw,width=640,height=360,framerate=30/1 \
                 ! x264enc tune=zerolatency key-int-max=30 ! rtph264pay config-interval=-1 pt=96 \
                 ! application/x-rtp,media=video,encoding-name=H264,payload=96 \
                 ! webrtcbin name=w bundle-policy=max-bundle",
            )
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
            let webrtc = pipeline.by_name("w").unwrap();
            pipeline.set_state(gst::State::Playing).unwrap();
            let offer =
                description(WebRTCSDPType::Offer, std::str::from_utf8(&offer).unwrap()).unwrap();
            set(&webrtc, "set-remote-description", &offer).unwrap();
            let answer = create(&webrtc, "create-answer", "answer").unwrap();
            set(&webrtc, "set-local-description", &answer).unwrap();
            let sdp = gathered_sdp(&webrtc).unwrap();
            let (body, content_type, status) = if json {
                (
                    json!({ "type": "answer", "sdp": sdp }).to_string(),
                    "application/json",
                    "200 OK",
                )
            } else {
                (sdp, "application/sdp", "201 Created")
            };
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            std::thread::sleep(Duration::from_secs(10));
            let _ = pipeline.set_state(gst::State::Null);
        });
        url
    }

    fn frames_from(url: String) -> usize {
        let frames = Arc::new(AtomicUsize::new(0));
        let counted = frames.clone();
        let worker = crate::camera::spawn(
            "test".into(),
            vec![Candidate {
                kind: printwrangler_core::camera::SourceKind::WebRtc,
                url,
                signaling: Some(Signaling::OfferAnswer),
            }],
            false,
            Arc::new(move |_: &str, w, h, _, _: &[u8]| {
                assert_eq!((w, h), (640, 360));
                counted.fetch_add(1, Ordering::Relaxed);
            }),
            |state| {
                eprintln!(
                    "state: {:?} live={} {}",
                    state.source, state.live, state.error
                )
            },
        );
        std::thread::sleep(Duration::from_secs(6));
        drop(worker);
        frames.load(Ordering::Relaxed)
    }

    /// Needs x264enc (gst-plugins-ugly) and a few seconds, so it only runs
    /// when asked: cargo test -- --ignored offer_answer
    #[test]
    #[ignore]
    fn offer_answer_with_whep_and_go2rtc_replies() {
        gst::init().unwrap();
        for json in [false, true] {
            let n = frames_from(serve_one(json));
            eprintln!("json={json}: {n} frames");
            assert!(n > 60, "json={json}: only {n} frames");
        }
    }
}
