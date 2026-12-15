# Developing PrintWrangler

PrintWrangler is Rust with a Qt Quick (QML) interface, joined by
[CXX-Qt](https://github.com/KDAB/cxx-qt). The interface uses KDE's Kirigami.
Video is decoded with GStreamer.

## Building

You need Rust, Qt 6 (base, declarative, svg), Kirigami and GStreamer (base,
good and bad plugins). On Arch or CachyOS:

```sh
sudo pacman -S --needed rust qt6-base qt6-declarative qt6-svg kirigami \
    gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
cargo build --release
cargo test
./target/release/printwrangler
```

To build the Arch package from your checkout's latest commit:

```sh
cd packaging/arch && makepkg -si
```

## Code layout

- `crates/printwrangler-core`: logic with unit tests and no Qt. Covers
  config, Moonraker status and ETA, filament (Happy Hare, Snapmaker U1 tools,
  Spoolman), the console buffer, when to notify, camera source candidates,
  and the best-fit grid.
- `crates/printwrangler-app`: the app.
  - `moonraker.rs`: one WebSocket thread per printer, with reconnect. It also
    carries console output, Spoolman lookups and print controls.
  - `tls.rs`: rustls (ring backend, system roots) for HTTPS printers.
  - `discover.rs`: mDNS browsing for `_moonraker._tcp` and `_snapmaker._tcp`.
  - `camera.rs`: one worker per camera (probe, then GStreamer or snapshots).
  - `webrtc.rs`: WebRTC signalling over HTTP and the `webrtcbin` receiver.
  - `runtime.rs`: owns the state, applies settings changes live and saves
    them, and publishes JSON to QML.
  - `bridge.rs`: the CXX-Qt `Backend` QObject.
  - `cpp/`: `FrameHub` (the latest frame per camera, safe to push from any
    thread), `CameraView` (a `QQuickItem` that uploads frames as textures,
    and zooms, rotates and flips them) and `Notifier` (desktop notifications
    over D-Bus).
  - `qml/`: `Main.qml` (the wall, toolbar, console tile, About),
    `PrinterTile.qml` (also used for broken-out camera panes),
    `ConsolePanel.qml`, `SettingsPage.qml` and `PrinterDialog.qml`.
- `packaging/`: desktop entry, AppStream metainfo and `arch/PKGBUILD`.

## Cameras

Cameras come from Moonraker's webcam list (`server.webcams.list`). For each
camera the app tries these sources in order and uses the first that works:

1. **Raw H.264 over HTTP**, decoded by GStreamer. `decodebin` picks VA-API
   (`vah264dec`) when it's available.
2. **WebRTC**, received with GStreamer's `webrtcbin`. Signalling follows
   camera-streamer (`webrtc-camerastreamer`, and v4l2-mpp on the U1), go2rtc
   (`webrtc-go2rtc`, via `api/webrtc`) or MediaMTX (`webrtc-mediamtx`, via
   WHEP). WebRTC isn't probed, since asking for it starts a session; it's
   tried, and skipped if it fails.
3. **MJPEG** (`multipart/x-mixed-replace`), also decoded by GStreamer.
4. **Snapshots** (JPEG or PNG), polled once a second.

HTTP sources are probed first and must answer with the matching
Content-Type. A source that fails before showing any frame (for example H.264
with no decoder installed) is skipped for ten minutes, so the next one gets a
turn. When the stream URL ends in `/webrtc`, the app tries the sibling
`stream.h264` first, then WebRTC, then `stream.mjpg` and `stream`. Streams are
scaled down to the size they're shown at before they reach the GPU.

### Snapmaker U1 (paxx12 Extended Firmware)

The U1's v4l2-mpp camera service is registered as `webrtc-camerastreamer` at
`/webcam/webrtc`. The same service also serves `/webcam/stream.h264` (1080p,
High profile, about 2 Mbit/s) and `/webcam/stream.mjpg` (about 50 Mbit/s at
full rate). PrintWrangler uses the H.264 stream; WebRTC from the same service
also works. The U1's `gui` camera, a mirror of the touchscreen, appears as a
thumbnail through its PNG snapshot. Its static pages return 502 when given a
query string, so the app never adds one.

## Debugging aids

- `PRINTWRANGLER_DEBUG=1` logs stream scaling, skipped sources and mouse
  wheel events.
- `PRINTWRANGLER_SOURCES=webrtc,snapshot` (any of `h264`, `webrtc`, `mjpeg`,
  `snapshot`) limits which camera sources are tried.
- `PRINTWRANGLER_OPEN=settings|add|about|edit:<host:port>|console:<host:port>`
  opens a page at start.
- `PRINTWRANGLER_GRAB=out.png PRINTWRANGLER_SIZE=WxH` saves the window after
  `PRINTWRANGLER_GRAB_DELAY` ms (default 6000) and quits. Use it with
  `QT_QPA_PLATFORM=offscreen` to check layouts at different window shapes.
- `printwrangler --probe <host>` connects without a window and prints the
  state and each camera's frame rate. `--discover` lists printers found on
  the network.
- `cargo test -- --ignored` also runs a WebRTC test against a local WHEP
  server (needs `x264enc`).

## Not done yet

- Janus WebRTC (`webrtc-janus`) cameras. go2rtc and MediaMTX are tested only
  against a local stand-in server.
- Moonraker's one-shot tokens for cameras behind Moonraker authorization; the
  API key is sent only to Moonraker itself.
- Slicer-based ETA and thumbnails; the ETA is based on file progress.
- Dropping to snapshots for small or hidden tiles.
