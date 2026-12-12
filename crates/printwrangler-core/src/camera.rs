//! Moonraker webcam entries, and which URL to try for each kind of stream.
//!
//! Moonraker only advertises one `stream_url` per camera, and on some
//! firmwares that is a WebRTC endpoint. Camera servers often serve cheaper
//! streams next to it (paxx12's v4l2-mpp on the Snapmaker U1 serves
//! `stream.h264` and `stream.mjpg` beside `webrtc`), so we list sibling
//! candidates and let the app probe them by Content-Type, best first.
//! WebRTC itself comes after raw H.264, which is cheaper to receive, and
//! before MJPEG.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Webcam {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub stream_url: String,
    #[serde(default)]
    pub snapshot_url: String,
    #[serde(default)]
    pub aspect_ratio: String,
    #[serde(default)]
    pub flip_horizontal: bool,
    #[serde(default)]
    pub flip_vertical: bool,
    #[serde(default)]
    pub rotation: i32,
    #[serde(default)]
    pub target_fps: Option<u32>,
}

fn yes() -> bool {
    true
}

impl Webcam {
    /// Width over height from `"16:9"`-style strings; 16:9 when missing or bad.
    pub fn aspect(&self) -> f64 {
        parse_aspect(&self.aspect_ratio).unwrap_or(16.0 / 9.0)
    }

    /// Embedded web pages (`iframe`), such as the U1's touchscreen mirror,
    /// are only useful to us through their snapshot.
    pub fn is_secondary(&self) -> bool {
        self.service == "iframe"
    }
}

pub fn parse_aspect(s: &str) -> Option<f64> {
    let (w, h) = s.split_once([':', '/', 'x'])?;
    let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0.0 && h > 0.0).then_some(w / h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// Raw Annex-B H.264 over HTTP.
    H264,
    /// multipart/x-mixed-replace JPEG stream.
    Mjpeg,
    /// WebRTC, negotiated over HTTP as `Candidate::signaling` says.
    WebRtc,
    /// One still image per request (JPEG or PNG).
    Snapshot,
}

/// How a WebRTC stream is negotiated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signaling {
    /// camera-streamer (and v4l2-mpp): POST `{"type":"request"}` for the
    /// server's offer, then POST the answer with the session id.
    CameraStreamer,
    /// go2rtc and MediaMTX (WHEP): POST our SDP offer, get the answer back.
    OfferAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: SourceKind,
    pub url: String,
    /// Set for `SourceKind::WebRtc` only.
    pub signaling: Option<Signaling>,
}

/// What a probe's Content-Type says the URL serves.
pub fn classify_content_type(content_type: &str) -> Option<SourceKind> {
    let ct = content_type.trim().to_ascii_lowercase();
    if ct.starts_with("video/h264") {
        Some(SourceKind::H264)
    } else if ct.starts_with("multipart/x-mixed-replace") {
        Some(SourceKind::Mjpeg)
    } else if ct.starts_with("image/") {
        Some(SourceKind::Snapshot)
    } else {
        None
    }
}

/// Makes a webcam URL absolute. Relative URLs live on the web front end,
/// not on Moonraker's port.
pub fn resolve_url(url: &str, web_base: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(url.to_owned());
    }
    let base = web_base.trim_end_matches('/');
    Some(if url.starts_with('/') {
        format!("{base}{url}")
    } else {
        format!("{base}/{url}")
    })
}

/// The query part of a URL, with its `?`, or "".
fn query(url: &str) -> &str {
    let url = url.split('#').next().unwrap_or(url);
    url.find('?').map_or("", |i| &url[i..])
}

/// The directory part of a URL, with a trailing slash, ignoring any query.
fn sibling_base(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rfind('/') {
        Some(i) => path[..=i].to_owned(),
        None => format!("{path}/"),
    }
}

/// URLs worth probing for this camera, best first. The snapshot is always last.
pub fn candidates(cam: &Webcam, web_base: &str) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let mut push = |kind, url: Option<String>, signaling| {
        if let Some(url) = url
            && !out.iter().any(|c| c.url == url)
        {
            out.push(Candidate {
                kind,
                url,
                signaling,
            });
        }
    };
    let stream = resolve_url(&cam.stream_url, web_base);

    if !cam.is_secondary()
        && let Some(stream) = &stream
    {
        let path = stream.split(['?', '#']).next().unwrap_or(stream);
        let dir = sibling_base(path);
        if path.trim_end_matches('/').ends_with("/webrtc") {
            let base = sibling_base(path.trim_end_matches('/'));
            // v4l2-mpp (paxx12 U1 firmware)
            push(SourceKind::H264, Some(format!("{base}stream.h264")), None);
            push(
                SourceKind::WebRtc,
                Some(stream.clone()),
                Some(Signaling::CameraStreamer),
            );
            push(SourceKind::Mjpeg, Some(format!("{base}stream.mjpg")), None);
            // camera-streamer
            push(SourceKind::Mjpeg, Some(format!("{base}stream")), None);
        } else if cam.service == "webrtc-go2rtc" {
            // e.g. http://host:1984/stream.html?src=cam: the API is beside the page.
            let q = query(stream);
            push(
                SourceKind::WebRtc,
                Some(format!("{dir}api/webrtc{q}")),
                Some(Signaling::OfferAnswer),
            );
            push(
                SourceKind::Mjpeg,
                Some(format!("{dir}api/stream.mjpeg{q}")),
                None,
            );
        } else if cam.service == "webrtc-mediamtx" {
            // e.g. http://host:8889/cam/: WHEP is at .../cam/whep.
            let url = if path.ends_with("/whep") {
                path.to_owned()
            } else {
                format!("{}/whep", path.trim_end_matches('/'))
            };
            push(SourceKind::WebRtc, Some(url), Some(Signaling::OfferAnswer));
        } else if cam.service.starts_with("mjpegstreamer")
            || cam.service == "uv4l-mjpeg"
            || cam.service.is_empty()
        {
            push(SourceKind::Mjpeg, Some(stream.clone()), None);
        }
    }
    push(
        SourceKind::Snapshot,
        resolve_url(&cam.snapshot_url, web_base),
        None,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(service: &str, stream: &str, snap: &str) -> Webcam {
        Webcam {
            name: "case".into(),
            enabled: true,
            service: service.into(),
            stream_url: stream.into(),
            snapshot_url: snap.into(),
            aspect_ratio: "16:9".into(),
            flip_horizontal: false,
            flip_vertical: false,
            rotation: 0,
            target_fps: Some(15),
        }
    }

    const BASE: &str = "http://10.10.10.104";

    #[test]
    fn u1_webrtc_gets_sibling_streams_first() {
        let c = candidates(
            &cam(
                "webrtc-camerastreamer",
                "/webcam/webrtc",
                "/webcam/snapshot.jpg",
            ),
            BASE,
        );
        let got: Vec<_> = c.iter().map(|c| (c.kind, c.url.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (SourceKind::H264, "http://10.10.10.104/webcam/stream.h264"),
                (SourceKind::WebRtc, "http://10.10.10.104/webcam/webrtc"),
                (SourceKind::Mjpeg, "http://10.10.10.104/webcam/stream.mjpg"),
                (SourceKind::Mjpeg, "http://10.10.10.104/webcam/stream"),
                (
                    SourceKind::Snapshot,
                    "http://10.10.10.104/webcam/snapshot.jpg"
                ),
            ]
        );
        assert_eq!(c[1].signaling, Some(Signaling::CameraStreamer));
        assert!(
            c.iter()
                .filter(|c| c.kind != SourceKind::WebRtc)
                .all(|c| c.signaling.is_none())
        );
    }

    #[test]
    fn go2rtc_and_mediamtx_get_webrtc() {
        let c = candidates(
            &cam(
                "webrtc-go2rtc",
                "http://cam.local:1984/stream.html?src=bed",
                "",
            ),
            BASE,
        );
        let got: Vec<_> = c
            .iter()
            .map(|c| (c.kind, c.url.as_str(), c.signaling))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    SourceKind::WebRtc,
                    "http://cam.local:1984/api/webrtc?src=bed",
                    Some(Signaling::OfferAnswer)
                ),
                (
                    SourceKind::Mjpeg,
                    "http://cam.local:1984/api/stream.mjpeg?src=bed",
                    None
                ),
            ]
        );
        for stream in [
            "http://cam.local:8889/bed/",
            "http://cam.local:8889/bed",
            "http://cam.local:8889/bed/whep",
        ] {
            let c = candidates(&cam("webrtc-mediamtx", stream, ""), BASE);
            assert_eq!(c[0].url, "http://cam.local:8889/bed/whep", "{stream}");
            assert_eq!(c[0].signaling, Some(Signaling::OfferAnswer));
        }
    }

    #[test]
    fn mjpeg_streamer_uses_stream_url() {
        let c = candidates(
            &cam(
                "mjpegstreamer-adaptive",
                "/webcam/?action=stream",
                "/webcam/?action=snapshot",
            ),
            BASE,
        );
        assert_eq!(c[0].kind, SourceKind::Mjpeg);
        assert_eq!(c[0].url, "http://10.10.10.104/webcam/?action=stream");
        assert_eq!(c[1].kind, SourceKind::Snapshot);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn iframe_is_snapshot_only() {
        let c = candidates(&cam("iframe", "/screen/", "/screen/snapshot"), BASE);
        assert_eq!(
            c,
            vec![Candidate {
                kind: SourceKind::Snapshot,
                url: "http://10.10.10.104/screen/snapshot".into(),
                signaling: None,
            }]
        );
    }

    #[test]
    fn absolute_urls_and_unknown_services() {
        let c = candidates(
            &cam(
                "hlsstream",
                "http://cam.local/x.m3u8",
                "http://cam.local/snap.jpg",
            ),
            BASE,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].url, "http://cam.local/snap.jpg");
        assert!(candidates(&cam("hlsstream", "", ""), BASE).is_empty());
    }

    #[test]
    fn content_types() {
        assert_eq!(classify_content_type("video/h264"), Some(SourceKind::H264));
        assert_eq!(
            classify_content_type("multipart/x-mixed-replace; boundary=frame"),
            Some(SourceKind::Mjpeg)
        );
        assert_eq!(
            classify_content_type("image/png"),
            Some(SourceKind::Snapshot)
        );
        assert_eq!(classify_content_type("text/html"), None);
    }

    #[test]
    fn aspects() {
        assert_eq!(parse_aspect("480:320"), Some(1.5));
        assert_eq!(parse_aspect("4/3"), Some(4.0 / 3.0));
        assert_eq!(parse_aspect("junk"), None);
        assert_eq!(parse_aspect("0:9"), None);
        let mut c = cam("", "", "");
        c.aspect_ratio.clear();
        assert!((c.aspect() - 16.0 / 9.0).abs() < 1e-9);
    }

    #[test]
    fn parses_moonraker_webcam_json() {
        let json = r#"{"name": "gui", "enabled": true, "icon": "mdiWebcam", "aspect_ratio": "480:320",
            "target_fps": 15, "target_fps_idle": 5, "location": "printer", "service": "iframe",
            "stream_url": "/screen/", "snapshot_url": "/screen/snapshot", "flip_horizontal": false,
            "flip_vertical": false, "rotation": 0, "source": "config", "extra_data": {}, "uid": "x"}"#;
        let w: Webcam = serde_json::from_str(json).unwrap();
        assert!(w.is_secondary());
        assert_eq!(w.aspect(), 1.5);
    }
}
