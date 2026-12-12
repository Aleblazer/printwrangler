//! One worker thread per camera: probe the candidate URLs best first, then
//! run the chosen source (GStreamer for H.264, MJPEG and WebRTC, HTTP
//! polling for snapshots) and hand RGBA frames to a `FrameSink`. Failures fall back to
//! probing again after a pause.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use printwrangler_core::camera::{Candidate, SourceKind, classify_content_type};

/// (camera id, width, height, stride, RGBA bytes)
pub type FrameSink = Arc<dyn Fn(&str, u32, u32, u32, &[u8]) + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CameraState {
    pub source: Option<SourceKind>,
    /// A frame has arrived from the current source.
    pub live: bool,
    pub error: String,
}

pub enum Control {
    /// The size the camera is shown at, in device pixels.
    Viewport {
        width: u32,
        height: u32,
    },
    Stop,
}

/// Stops its thread when dropped.
pub struct Worker {
    tx: Sender<Control>,
}

impl Worker {
    pub fn viewport(&self, width: u32, height: u32) {
        let _ = self.tx.send(Control::Viewport { width, height });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Control::Stop);
    }
}

const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(1);
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(3);
const RETRY_WITHOUT_SOURCE: Duration = Duration::from_secs(10);
const STALL: Duration = Duration::from_secs(15);
const RETRY_SKIPPED_AFTER: Duration = Duration::from_secs(600);

pub fn spawn(
    id: String,
    candidates: Vec<Candidate>,
    // The printer is on HTTPS with a certificate the user chose to accept.
    allow_untrusted: bool,
    frames: FrameSink,
    report: impl Fn(CameraState) + Send + 'static,
) -> Worker {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name(format!("camera-{id}"))
        .spawn(move || {
            let mut cam = Cam {
                id,
                frames,
                rx,
                viewport: (0, 0),
                allow_untrusted,
            };
            let agent = crate::tls::http_agent(allow_untrusted);
            let candidates = only_wanted(candidates);
            // Sources that failed before showing a single frame, e.g. H.264
            // with no decoder installed, are passed over for a while so the
            // next candidate gets a turn.
            let mut skipped = vec![false; candidates.len()];
            let mut skipped_at = Instant::now();
            loop {
                if skipped_at.elapsed() > RETRY_SKIPPED_AFTER {
                    skipped.fill(false);
                }
                let Some((index, found)) = candidates
                    .iter()
                    .enumerate()
                    .find(|(i, c)| !skipped[*i] && probe(&agent, c).is_ok())
                else {
                    report(CameraState {
                        error: "no usable stream or snapshot".into(),
                        ..Default::default()
                    });
                    if cam.wait(RETRY_WITHOUT_SOURCE) {
                        return;
                    }
                    continue;
                };
                report(CameraState {
                    source: Some(found.kind),
                    ..Default::default()
                });
                let went_live = std::cell::Cell::new(false);
                let live = || {
                    went_live.set(true);
                    report(CameraState {
                        source: Some(found.kind),
                        live: true,
                        error: String::new(),
                    })
                };
                let outcome = match found.kind {
                    SourceKind::H264 | SourceKind::Mjpeg => cam.run_gst(found, &live),
                    SourceKind::WebRtc => cam.run_webrtc(&agent, found, &live),
                    SourceKind::Snapshot => cam.run_snapshots(&agent, &found.url, &live),
                };
                match outcome {
                    Outcome::Stopped => return,
                    Outcome::Failed(error) => {
                        if !went_live.get() {
                            skipped[index] = true;
                            skipped_at = Instant::now();
                            if std::env::var_os("PRINTWRANGLER_DEBUG").is_some() {
                                eprintln!("printwrangler: {} skips {}: {error}", cam.id, found.url);
                            }
                        }
                        report(CameraState {
                            source: Some(found.kind),
                            live: false,
                            error,
                        });
                        if cam.wait(RETRY_AFTER_FAILURE) {
                            return;
                        }
                    }
                }
            }
        });
    Worker { tx }
}

/// PRINTWRANGLER_SOURCES=webrtc,snapshot (say) keeps only those kinds of
/// source, for trying one that would otherwise not be picked.
fn only_wanted(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let Ok(wanted) = std::env::var("PRINTWRANGLER_SOURCES") else {
        return candidates;
    };
    let wanted: Vec<String> = wanted
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    candidates
        .into_iter()
        .filter(|c| {
            let kind = serde_json::to_value(c.kind).ok();
            wanted
                .iter()
                .any(|w| kind.as_ref().and_then(|k| k.as_str()) == Some(w.as_str()))
        })
        .collect()
}

/// Checks the URL answers with the Content-Type its kind needs. Only the
/// headers are read, so this is cheap for streams too. WebRTC can only be
/// tried, since asking for an offer starts a session.
pub fn probe(agent: &ureq::Agent, candidate: &Candidate) -> Result<(), String> {
    if candidate.kind == SourceKind::WebRtc {
        return Ok(());
    }
    let response = agent
        .get(&candidate.url)
        .call()
        .map_err(|e| e.to_string())?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match classify_content_type(content_type) {
        Some(kind) if kind == candidate.kind => Ok(()),
        _ => Err(format!("serves {content_type:?}")),
    }
}

enum Outcome {
    Stopped,
    Failed(String),
}

struct Cam {
    id: String,
    frames: FrameSink,
    rx: Receiver<Control>,
    viewport: (u32, u32),
    allow_untrusted: bool,
}

impl Cam {
    /// Waits, handling controls. True when the worker should stop.
    fn wait(&mut self, duration: Duration) -> bool {
        let until = Instant::now() + duration;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match self.rx.recv_timeout(left) {
                Ok(Control::Viewport { width, height }) => self.viewport = (width, height),
                Ok(Control::Stop) | Err(RecvTimeoutError::Disconnected) => return true,
                Err(RecvTimeoutError::Timeout) => return false,
            }
        }
    }

    /// Handles queued controls without blocking. True when the worker should stop.
    fn drain(&mut self) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(Control::Viewport { width, height }) => self.viewport = (width, height),
                Ok(Control::Stop) | Err(mpsc::TryRecvError::Disconnected) => return true,
                Err(mpsc::TryRecvError::Empty) => return false,
            }
        }
    }

    fn run_snapshots(&mut self, agent: &ureq::Agent, url: &str, live: &dyn Fn()) -> Outcome {
        let mut failures = 0;
        let mut first = true;
        loop {
            match fetch_snapshot(agent, url) {
                Ok(img) => {
                    failures = 0;
                    (self.frames)(
                        &self.id,
                        img.width(),
                        img.height(),
                        img.width() * 4,
                        img.as_raw(),
                    );
                    if first {
                        first = false;
                        live();
                    }
                }
                Err(e) => {
                    failures += 1;
                    if failures >= 5 {
                        return Outcome::Failed(e);
                    }
                }
            }
            if self.wait(SNAPSHOT_INTERVAL) {
                return Outcome::Stopped;
            }
        }
    }

    fn run_gst(&mut self, source: &Candidate, live: &dyn Fn()) -> Outcome {
        match self.try_run_gst(source, live) {
            Ok(outcome) => outcome,
            Err(e) => Outcome::Failed(e),
        }
    }

    fn try_run_gst(&mut self, source: &Candidate, live: &dyn Fn()) -> Result<Outcome, String> {
        // Raw H.264 over HTTP has no timestamps and joins mid-GOP: h264parse
        // waits for SPS/PPS, decodebin picks vah264dec when VA-API is there.
        let decode = match source.kind {
            SourceKind::H264 => "h264parse ! decodebin",
            _ => "multipartdemux single-stream=true ! jpegdec",
        };
        let pipeline = launch(&format!(
            "souphttpsrc name=src is-live=true do-timestamp=true timeout=10 ! {decode} ! {OUTPUT}"
        ))?;
        let _guard = NullOnDrop(pipeline.clone());
        let src = by_name(&pipeline, "src")?;
        src.set_property("location", &source.url);
        if self.allow_untrusted {
            src.set_property("ssl-strict", false);
        }
        let output = self.output(&pipeline)?;
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| format!("can't start pipeline: {e}"))?;
        self.run_pipeline(&pipeline, output, live)
    }

    fn run_webrtc(&mut self, agent: &ureq::Agent, source: &Candidate, live: &dyn Fn()) -> Outcome {
        match self.try_run_webrtc(agent, source, live) {
            Ok(outcome) => outcome,
            Err(e) => Outcome::Failed(e),
        }
    }

    fn try_run_webrtc(
        &mut self,
        agent: &ureq::Agent,
        source: &Candidate,
        live: &dyn Fn(),
    ) -> Result<Outcome, String> {
        let pipeline = launch(OUTPUT)?;
        let _guard = NullOnDrop(pipeline.clone());
        let output = self.output(&pipeline)?;
        let webrtc = crate::webrtc::add_receiver(&pipeline, &output.conv)?;
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| format!("can't start pipeline: {e}"))?;
        crate::webrtc::negotiate(&webrtc, agent, source)?;
        self.run_pipeline(&pipeline, output, live)
    }

    /// The pipeline's output elements, with the scale set for the current
    /// viewport before it starts.
    fn output(&self, pipeline: &gst::Pipeline) -> Result<Output, String> {
        let output = Output {
            caps: by_name(pipeline, "caps")?,
            conv: by_name(pipeline, "conv")?,
            sink: by_name(pipeline, "sink")?
                .downcast::<gst_app::AppSink>()
                .map_err(|_| "sink isn't an appsink".to_string())?,
            scale: Scale::default(),
        };
        let mut output = output;
        output
            .scale
            .apply(&output.caps, &output.conv, self.viewport);
        Ok(output)
    }

    /// Pulls frames from a playing pipeline until told to stop, or it fails
    /// or stalls.
    fn run_pipeline(
        &mut self,
        pipeline: &gst::Pipeline,
        mut out: Output,
        live: &dyn Fn(),
    ) -> Result<Outcome, String> {
        let bus = pipeline.bus().ok_or("no bus")?;
        let mut last_frame = Instant::now();
        let mut first = true;

        loop {
            if self.drain() {
                return Ok(Outcome::Stopped);
            }
            out.scale.apply(&out.caps, &out.conv, self.viewport);
            if let Some(sample) = out.sink.try_pull_sample(gst::ClockTime::from_mseconds(100))
                && self.push_sample(&sample)
            {
                last_frame = Instant::now();
                if first {
                    first = false;
                    live();
                    // The source size is known now, so scaling can start.
                    out.scale.apply(&out.caps, &out.conv, self.viewport);
                }
            }
            while let Some(msg) = bus.pop() {
                match msg.view() {
                    gst::MessageView::Error(e) => {
                        return Ok(Outcome::Failed(e.error().to_string()));
                    }
                    gst::MessageView::Eos(_) => {
                        return Ok(Outcome::Failed("the stream ended".into()));
                    }
                    _ => {}
                }
            }
            if last_frame.elapsed() > STALL {
                return Ok(Outcome::Failed(format!(
                    "no frames for {} s",
                    STALL.as_secs()
                )));
            }
        }
    }

    fn push_sample(&self, sample: &gst::Sample) -> bool {
        let (Some(caps), Some(buffer)) = (sample.caps(), sample.buffer()) else {
            return false;
        };
        let Ok(info) = gst_video::VideoInfo::from_caps(caps) else {
            return false;
        };
        let Ok(frame) = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info) else {
            return false;
        };
        let Ok(data) = frame.plane_data(0) else {
            return false;
        };
        let stride = frame.plane_stride()[0];
        if stride <= 0 {
            return false;
        }
        (self.frames)(&self.id, frame.width(), frame.height(), stride as u32, data);
        true
    }
}

/// Decoded video in, scaled RGBA frames out.
const OUTPUT: &str = "videoconvertscale name=conv ! capsfilter name=caps \
                      ! appsink name=sink sync=false max-buffers=1 drop=true";

struct Output {
    caps: gst::Element,
    conv: gst::Element,
    sink: gst_app::AppSink,
    scale: Scale,
}

fn launch(description: &str) -> Result<gst::Pipeline, String> {
    gst::parse::launch(description)
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline".to_string())
}

fn by_name(pipeline: &gst::Pipeline, name: &str) -> Result<gst::Element, String> {
    pipeline.by_name(name).ok_or(format!("no {name} element"))
}

struct NullOnDrop(gst::Pipeline);

impl Drop for NullOnDrop {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

/// Scales decoded video down to the size it is shown at, so small tiles cost
/// little to convert and upload. Never scales up.
#[derive(Default)]
struct Scale {
    applied: Option<Option<u32>>,
}

impl Scale {
    fn apply(&mut self, caps: &gst::Element, conv: &gst::Element, viewport: (u32, u32)) {
        let source_width = conv
            .static_pad("sink")
            .and_then(|p| p.current_caps())
            .and_then(|c| c.structure(0).and_then(|s| s.get::<i32>("width").ok()))
            .unwrap_or(0)
            .max(0) as u32;
        let width = target_width(viewport.0, source_width);
        if self.applied == Some(width) {
            return;
        }
        // Only update for real changes, since each one renegotiates.
        if let (Some(Some(old)), Some(new)) = (self.applied, width)
            && old.abs_diff(new) * 10 < old
        {
            return;
        }
        self.applied = Some(width);
        if std::env::var_os("PRINTWRANGLER_DEBUG").is_some() {
            eprintln!(
                "printwrangler: {} scaled to {} (viewport {}x{}, source width {source_width})",
                caps.parent()
                    .map(|p| p.name().to_string())
                    .unwrap_or_default(),
                width.map_or("full size".into(), |w| format!("width {w}")),
                viewport.0,
                viewport.1
            );
        }
        let mut builder = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1));
        if let Some(w) = width {
            builder = builder.field("width", w as i32);
        }
        caps.set_property("caps", builder.build());
    }
}

/// None means full size.
fn target_width(viewport_width: u32, source_width: u32) -> Option<u32> {
    if viewport_width == 0 || source_width == 0 || viewport_width * 10 >= source_width * 9 {
        return None;
    }
    Some(viewport_width.div_ceil(16).max(4) * 16)
}

fn fetch_snapshot(agent: &ureq::Agent, url: &str) -> Result<image::RgbaImage, String> {
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(32 << 20)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    Ok(img.to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::target_width;

    #[test]
    fn scaling_rules() {
        assert_eq!(target_width(0, 1920), None); // size not known yet
        assert_eq!(target_width(640, 0), None); // source not known yet
        assert_eq!(target_width(1800, 1920), None); // close enough to full
        assert_eq!(target_width(3000, 1920), None); // never upscale
        assert_eq!(target_width(641, 1920), Some(656));
        assert_eq!(target_width(10, 1920), Some(64));
    }
}
