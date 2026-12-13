# PrintWrangler

A lightweight Linux app for watching several Klipper printers at once: their
camera feeds, with print progress over each one. It works through Moonraker, so
it works with any printer that Mainsail or Fluidd can drive. It also shows the
loaded filament, each printer's console, and desktop notifications when a print
finishes, pauses or fails. Out of the box it only watches; sending G-code and
pausing or cancelling prints can be turned on in Settings.

The main goal is a layout that suits any window shape. Tiles are arranged by a
best-fit grid computed from the window's aspect ratio and the cameras' aspect
ratios. That way the layout holds up in a portrait monitor, an ultrawide strip,
or whatever size a tiling compositor (Niri, Hyprland) hands it. Each tile then
drops detail as it shrinks: full status, then one line, then a name and a bar.

Built with Rust, CXX-Qt and QML (with Kirigami). It runs natively on Wayland
under KDE Plasma, Niri, Hyprland and others.

## Installing

On Arch or CachyOS, build and install a package from this checkout's latest
commit:

```sh
cd packaging/arch && makepkg -si
```

This installs `printwrangler`, its desktop entry, icon and AppStream metadata.
For hardware H.264 decoding, also install `gst-plugin-va`. Without it,
`gst-libav` decodes in software. With neither, PrintWrangler falls back to
MJPEG or snapshots. WebRTC cameras also need `libnice`.

## Using it

Start it from your app launcher, or from a terminal:

```sh
printwrangler                              # printers from settings
printwrangler 10.10.10.104 voron.local     # just these printers, for this session
printwrangler --discover                   # list printers found on the network
printwrangler --probe 10.10.10.104         # no window: print state and frame rates
```

Add printers in **Settings…** (Ctrl+,). Printers that announce themselves on
the network (Moonraker with zeroconf, Snapmaker) are listed there, ready to add.
Changes apply at once and are saved to `~/.config/printwrangler/config.toml`
(readable only by you, since it can hold API keys). You can also edit that file
by hand:

```toml
[options]
# notify_finished = true          # desktop notifications (all on by default)
# notify_paused = true
# notify_failed = true            # failed, cancelled, or Klipper shut down
# notify_connection_lost = true   # offline for 30 s mid-print
# console_commands = false        # send G-code from the console
# print_controls = false          # pause, resume, cancel, emergency stop

[[printer]]
name = "U1"
host = "10.10.10.104"        # a port here is Moonraker's (default 7125, or 443 with https)
# web_port = 80              # where relative camera URLs are served
# hidden_cameras = ["gui"]   # Moonraker webcam names to leave out
# https = true               # behind an HTTPS reverse proxy
# allow_untrusted_certificate = true  # e.g. a self-signed certificate
# api_key = "…"              # if Moonraker requires one
# cameras = { case = { rotation = 90, flip_horizontal = true } }  # overrides Moonraker's
```

The toolbar appears when you move the pointer and hides when it rests. Other
controls:

- **Right-click a tile** (or long-press it) for crop, camera choice, the
  printer's web interface and editing.
- **Scroll** (or pinch) over a camera to zoom in on that point, up to 8×.
  **Drag** to move around a zoomed or cropped picture. While zoomed, the
  stream is fetched at a higher resolution, up to the camera's own.
- **Double-click a tile** to reset its zoom, or, when not zoomed, to switch
  between fit and crop.
- **Click a thumbnail** to make it the main camera.
- **Own Pane** in a tile's menu gives one of its cameras a grid pane of its
  own, right after the printer's tile, labelled with just the status dot and
  printer name. It zooms and crops on its own; **Back to …'s Tile** in the
  pane's menu returns it. The last camera always stays in the tile.
- **Click the terminal icon** on a tile (or **Console** in its menu) to see
  the printer's console: Moonraker's recent history, then live output, with
  errors in red. A red dot on the icon means errors you haven't seen yet.
  The console is one more tile in the grid, right after its printer's, so it
  never covers a camera. Click the icon again to close it.
  With console commands on, a command line appears at the bottom (Up and
  Down recall earlier commands).
- With print controls on, the console and the tile menu offer **Pause**,
  **Resume**, **Cancel Print…** and **Emergency Stop…**. The last two ask
  first.
- **F11** toggles full screen. **Esc** closes the console, leaves full screen
  or closes a page. **Ctrl+Q** quits.

Filament shows under the file name. Each tool (Snapmaker U1) or MMU gate
(Happy Hare) gets a colour swatch, ringed when it's in use and hollow when
empty. With Spoolman set up in Moonraker, the active spool's name, material
and remaining weight are shown too.

Notifications use the desktop's notification service. Clicking one brings
PrintWrangler forward. Failures are sent as critical, so they stay until
dismissed. **Send Test Notification** in Settings checks they get through.

Window size, full screen, and each printer's camera, crop, per-camera
zoom and broken-out panes are remembered in `~/.local/state/printwrangler/view.ini`.

## Cameras

Cameras come from Moonraker's webcam list (`server.webcams.list`). For each
camera the app probes the candidate URLs in order and uses the first one whose
Content-Type matches:

1. **Raw H.264 over HTTP**, decoded by GStreamer. `decodebin` picks VA-API
   (`vah264dec`) when it's available.
2. **WebRTC**, received with GStreamer's `webrtcbin`. Signalling follows
   camera-streamer (`webrtc-camerastreamer`, and v4l2-mpp on the U1), go2rtc
   (`webrtc-go2rtc`, via `api/webrtc`) or MediaMTX (`webrtc-mediamtx`, via
   WHEP). WebRTC isn't probed, since asking for it starts a session; it's
   tried, and skipped if it fails.
3. **MJPEG** (`multipart/x-mixed-replace`), also decoded by GStreamer.
4. **Snapshots** (JPEG or PNG), polled once a second.

A source that fails before showing any frame (for example H.264 with no
decoder installed) is skipped for ten minutes, so the next one gets a turn.
When the stream URL ends in `/webrtc`, the app tries the sibling
`stream.h264` first, then WebRTC, then `stream.mjpg` and `stream`. Streams are
scaled down to the size they're shown at before they reach the GPU.

Rotation and flips come from Moonraker's webcam settings. To change them for
PrintWrangler only, use the rotation and flip buttons beside each camera in the
printer's editor.

### Snapmaker U1 (paxx12 Extended Firmware)

The U1's v4l2-mpp camera service is registered as `webrtc-camerastreamer` at
`/webcam/webrtc`. The same service also serves `/webcam/stream.h264` (1080p,
High profile, about 2 Mbit/s) and `/webcam/stream.mjpg` (about 50 Mbit/s at
full rate). PrintWrangler uses the H.264 stream. WebRTC from the same service
also works (`PRINTWRANGLER_SOURCES=webrtc` forces it). The U1's `gui` camera, a mirror of
the touchscreen, appears as a thumbnail through its PNG snapshot. Note that its
static pages return 502 when given a query string, so the app never adds one.

## Layout

- `crates/printwrangler-core`: pure logic with unit tests. Covers config, Moonraker
  status merging and ETA, filament (Happy Hare, U1 tools, Spoolman), the
  console buffer, when to notify, camera source candidates, and the best-fit
  grid.
- `crates/printwrangler-app`: the app.
  - `moonraker.rs`: one WebSocket thread per printer, with reconnect. It
    also carries console output, Spoolman lookups and print controls.
  - `tls.rs`: rustls (ring backend, system roots) for HTTPS printers.
  - `webrtc.rs`: WebRTC signalling over HTTP and the `webrtcbin` receiver.
  - `discover.rs`: mDNS browsing for `_moonraker._tcp` and `_snapmaker._tcp`.
  - `camera.rs`: one worker per camera (probe, then GStreamer or snapshots).
  - `runtime.rs`: owns the state, applies settings changes live and saves
    them, and publishes JSON to QML.
  - `bridge.rs`: the CXX-Qt `Backend` QObject.
  - `cpp/`: `FrameHub` (the latest frame per camera, safe to push from any
    thread), `CameraView` (a `QQuickItem` that uploads frames as textures,
    and zooms, rotates and flips them) and `Notifier` (desktop
    notifications over D-Bus).
  - `qml/`: `Main.qml` (the wall, toolbar, console drawer, About),
    `PrinterTile.qml`, `ConsolePanel.qml`, `SettingsPage.qml` and
    `PrinterDialog.qml`.
- `packaging/`: desktop entry, AppStream metainfo and `arch/PKGBUILD`.

Debug aids: `PRINTWRANGLER_DEBUG=1` logs stream scaling, skipped sources and
mouse wheel events. `PRINTWRANGLER_SOURCES=webrtc,snapshot` (any of `h264`,
`webrtc`, `mjpeg`, `snapshot`) limits which camera sources are tried.
`cargo test -- --ignored` also runs a WebRTC test against a local
WHEP server (needs `x264enc`).
`PRINTWRANGLER_OPEN=settings|add|about|edit:<host:port>|console:<host:port>`
opens a page at start.
`PRINTWRANGLER_GRAB=out.png PRINTWRANGLER_SIZE=WxH` saves the window after
`PRINTWRANGLER_GRAB_DELAY` ms (default 6000) and quits. Use it with
`QT_QPA_PLATFORM=offscreen` to check layouts at different window shapes.

## Not done yet

- Janus WebRTC (`webrtc-janus`) cameras. go2rtc and MediaMTX are tested only
  against a local stand-in server, not the real thing.
- Moonraker's one-shot tokens for cameras behind Moonraker authorization;
  the API key is sent only to Moonraker itself.
- Slicer-based ETA and thumbnails; the ETA is file-progress based.
- Dropping to snapshots for small or hidden tiles.
- A homepage URL in the metainfo, once the project is published.
