# PrintWall

A lightweight Linux app for watching several Klipper printers at once: their
camera feeds, with print progress over each one. It works through Moonraker, so
it works with any printer that Mainsail or Fluidd can drive.

The main goal is a layout that suits any window shape. Tiles are arranged by a
best-fit grid computed from the window's aspect ratio and the cameras' aspect
ratios. That way the layout holds up in a portrait monitor, an ultrawide strip,
or whatever size a tiling compositor (Niri, Hyprland) hands it. Each tile then
drops detail as it shrinks: full status, then one line, then a name and a bar.

Built with Rust, CXX-Qt and QML (with Kirigami). It runs natively on Wayland
under KDE Plasma, Niri, Hyprland and others.

## Running

```sh
cargo run --release -- 10.10.10.104 voron.local     # printers on the command line
cargo run --release                                 # printers from the config file
cargo run --release -- --probe 10.10.10.104         # no window: print state and frame rates
```

On first run without hosts, a commented example config is written to
`$XDG_CONFIG_HOME/printwall/config.toml`:

```toml
[[printer]]
name = "U1"
host = "10.10.10.104"        # a port here is Moonraker's (default 7125)
# web_port = 80              # where relative camera URLs are served
# hidden_cameras = ["gui"]   # Moonraker webcam names to leave out
```

F11 toggles full screen. Double-click a tile to switch between fit and crop.
Click a thumbnail to make it the tile's main camera.

## Cameras

Cameras come from Moonraker's webcam list (`server.webcams.list`). For each
camera the app probes the candidate URLs in order and uses the first one whose
Content-Type matches:

1. **Raw H.264 over HTTP**, decoded by GStreamer. `decodebin` picks VA-API
   (`vah264dec`) when it's available.
2. **MJPEG** (`multipart/x-mixed-replace`), also decoded by GStreamer.
3. **Snapshots** (JPEG or PNG), polled once a second.

Moonraker often advertises a WebRTC URL that a native client can't use
directly. When the stream URL ends in `/webrtc`, the app tries the sibling
`stream.h264`, `stream.mjpg` and `stream` URLs first. Streams are scaled down
to the size they're shown at before they reach the GPU.

### Snapmaker U1 (paxx12 Extended Firmware)

The U1's v4l2-mpp camera service is registered as `webrtc-camerastreamer` at
`/webcam/webrtc`. The same service also serves `/webcam/stream.h264` (1080p,
High profile, about 2 Mbit/s) and `/webcam/stream.mjpg` (about 50 Mbit/s at
full rate). PrintWall uses the H.264 stream. The U1's `gui` camera, a mirror of
the touchscreen, appears as a thumbnail through its PNG snapshot. Note that its
static pages return 502 when given a query string, so the app never adds one.

## Layout

- `crates/printwall-core`: pure logic with unit tests. Covers config, Moonraker
  status merging and ETA, camera source candidates, and the best-fit grid.
- `crates/printwall-app`: the app.
  - `moonraker.rs`: one WebSocket thread per printer, with reconnect.
  - `camera.rs`: one worker per camera (probe, then GStreamer or snapshots).
  - `runtime.rs`: owns the state and publishes JSON to QML.
  - `bridge.rs`: the CXX-Qt `Backend` QObject.
  - `cpp/`: `FrameHub` (the latest frame per camera, safe to push from any
    thread) and `CameraView`, a `QQuickItem` that uploads frames as textures.
  - `qml/`: `Main.qml` (the wall) and `PrinterTile.qml`.

Debug aids: `PRINTWALL_DEBUG=1` logs stream scaling.
`PRINTWALL_GRAB=out.png PRINTWALL_SIZE=WxH` saves the window after
`PRINTWALL_GRAB_DELAY` ms (default 6000) and quits. Use it with
`QT_QPA_PLATFORM=offscreen` to check layouts at different window shapes.

## Not done yet

- WebRTC, for camera-streamer setups that have no plain stream next to it.
- HTTPS and Moonraker API keys (LAN plain HTTP only for now).
- Camera rotation from Moonraker's settings. Flips are applied.
- Slicer-based ETA and thumbnails; the ETA is file-progress based.
- Dropping to snapshots for small or hidden tiles; a settings UI; desktop file
  and packaging.
