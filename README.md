<p align="center"><img src="assets/logo.svg" width="72" height="72" alt=""></p>

<h1 align="center">Reaper Vision</h1>

<p align="center"><b>See everything. Own every frame.</b><br>
An open-source, local-only NVR and control portal for Reolink cameras, written in Rust.</p>

---

Reaper Vision connects to the Reolink cameras on your network, shows them live in a
browser dashboard, lets you steer and configure them, and records straight to your own
disk. No cloud, no subscription, no accounts.

It speaks Reolink's native **Baichuan** protocol (TCP 9000), so it works even when the
camera's HTTP, RTSP and ONVIF services are switched off, which is the default on
current firmware.

## Features

- **Multi-camera live grid** with an automatic layout, plus a full-screen view per camera with SD/HD switching.
- **Discovery**: finds cameras on your LAN using Reolink's UDP broadcast, ONVIF WS-Discovery and a port-9000 sweep, and confirms each one with a Baichuan handshake.
- **Recording**: continuous (24/7), motion-triggered with pre-roll and post-roll, or manual.
  - Files are written as MPEG-TS while recording, so a crash or power cut loses nothing. Each segment is then remuxed to MP4 with a thumbnail.
  - Retention by age and total size. Leftovers from a crash are recovered at the next start.
- **Motion and AI events** (person, vehicle, animal) pushed by the camera, shown live with toasts and kept in an event timeline.
- **Controls**: pan/tilt pad with diagonals (hold to move), saved positions, auto-tracking, floodlight and siren with live on/off state, IR night vision, status LED, snapshots and reboot. Zoom and focus appear on cameras that have them.
- **Camera settings over the native protocol.** Nothing has to be enabled in the Reolink app, and changes apply instantly:
  - picture (brightness, contrast, saturation, sharpness, hue)
  - flip and mirror
  - Reolink logo watermark, camera name and date/time overlays
  - day/night mode, IR lights and the day/night switch point
  - anti-flicker, backlight and noise reduction
  - resolution, frame rate, bitrate and H.264/H.265 for both streams
  - motion sensitivity, smart detection types and auto-tracking
  - floodlight automation and brightness, speaker volume
  - device name, clock sync, and the RTSP/ONVIF/HTTP services for other apps
- **Low-latency live view**: about 0.1 s behind the camera on a local network.
  - a raw **API console** for any other command
- **Other camera types**: any RTSP camera.
- **Dashboard**:
  - A dark design that follows the [Reaper Mesh](https://reapermesh.com) design system.
  - Works on phones.
  - Optional password.
  - Updates live over Server-Sent Events.
- **One program**: a desktop app with the UI built in, which can also run as a headless server. The only runtime dependency is `ffmpeg`.

## Quick start

1. **Install ffmpeg** and make sure it's on your `PATH`.
   - Windows: `winget install Gyan.FFmpeg` or `choco install ffmpeg`
   - macOS: `brew install ffmpeg`
   - Debian/Ubuntu: `sudo apt install ffmpeg`
2. **Build and run** (needs [Rust](https://rustup.rs) 1.85+):
   ```sh
   cargo run --release
   ```
3. The **Reaper Vision window** opens. Either:
   - click **Scan my network**, or
   - add a camera by IP with its user name and password.

Reaper Vision is a desktop app: start `reaper-vision` (double-click it on Windows) and the
dashboard opens in its own window. No browser and no separate server are needed. Cameras
record while the app is open; closing the window stops it cleanly.

The first run creates `reaper-vision.toml` (configuration) and a `recordings/` folder beside
the program. When started by double-click, the log goes to `reaper-vision.log` in the same place.

### Run it as a server instead

For an always-on recorder on a headless machine, run it without the window and open
**http://localhost:8787** in any browser:

```sh
reaper-vision serve
```

To build a server-only binary with no window support at all (for example on a Linux box
without a desktop): `cargo build --release --no-default-features`. The app window needs
WebView2 on Windows (built into Windows 11) or WebKitGTK on Linux.

### Reach it from other devices

Reaper Vision listens on `127.0.0.1` by default. To open it from your phone or another computer:

```sh
reaper-vision --bind 0.0.0.0:8787
```

**Set a dashboard password first** (Settings › Dashboard access). Anyone who can reach the
port can otherwise watch and control your cameras.

## Command line

```text
reaper-vision [serve]            Run the dashboard and recorder (default)
reaper-vision discover           Scan the LAN for cameras and print them
reaper-vision probe <host> --password <pw> [--snapshot out.jpg]
                                 Log in to one camera, print model/firmware, test the video stream

Options: --config <file>  (env REAPER_CONFIG, default reaper-vision.toml)
         --bind <addr>    (env REAPER_BIND, overrides the config file)
```

Logging uses `RUST_LOG`. For example, `RUST_LOG=debug,ffmpeg=debug` shows ffmpeg's own output.

## Configuration

Everything can be set from the dashboard. You can also edit `reaper-vision.toml` while
Reaper Vision is stopped:

```toml
[server]
bind = "127.0.0.1:8787"
password = ""            # dashboard password (empty = none)
ffmpeg = "ffmpeg"        # path to ffmpeg if it isn't on PATH

[storage]
path = "recordings"
retention_days = 14      # 0 keeps forever
max_gb = 0.0             # 0 = no size cap
segment_minutes = 10

[[camera]]
id = "front-door"
name = "Front Door"
kind = "baichuan"        # baichuan | rtsp
host = "192.168.1.50"
port = 9000
channel = 0              # NVR / Home Hub channel; 0 for a standalone camera
username = "admin"
password = "…"
record_mode = "motion"   # off | continuous | motion
record_stream = "main"   # main | sub
pre_roll_secs = 5
post_roll_secs = 20
```

> **Security note:** camera passwords are stored in plain text in this file, the same as
> most NVR software. Keep it private. The dashboard never sends them to the browser.

### Upgrading from 0.1

If `REAPER_HOST` (and `REAPER_USER`, `REAPER_PASSWORD`, `REAPER_NAME`) are set, that camera
is imported into the config file on start.

## How it works

```
                   ┌──────────── Reaper Vision ─────────────┐
 Reolink camera ──►│ Baichuan conn ─► StreamHub (main) ─┬─► Recorder ─► .ts ─► .mp4 + .jpg
  (TCP 9000)       │   │  control      StreamHub (sub)  ├─► LiveView (ffmpeg → MJPEG) ─► browser
                   │   └─ motion push ─► MotionState ───┘                              ▲
 RTSP ────────────►│ ffmpeg source ─► StreamHub                     axum: REST · SSE · /media
                   └────────────────────────────────────────┘
```

- **One TCP connection per camera.** Control requests, video streams and motion pushes are
  multiplexed on it and routed by message id and number (`src/bc/conn.rs`).
- **Streams run on demand.** A stream starts only while someone is watching, or while the
  recorder needs it. It stops 20 seconds after the last viewer leaves.
- **Live view** decodes the stream to MJPEG with ffmpeg, so every browser can play it
  without plugins. Grids with more than four cameras switch to polled stills, to stay under
  the browser's connection limit.
- **Recording** copies the camera's H.264/H.265 bitstream with no re-encoding, using the
  camera's own frame timestamps.

| Path | What |
|---|---|
| `src/bc/` | Baichuan protocol: framing, XOR/AES crypto, BcMedia parser, multiplexed connection |
| `src/native.rs`, `src/bc/tree.rs` | Camera settings over the native protocol (read, edit, write back) |
| `src/http_api.rs` | Optional Reolink HTTP API client, not needed by the dashboard |
| `src/camera.rs` | Per-camera session: connect/backoff, streams, motion, all controls |
| `src/hub.rs` | On-demand stream fan-out with keyframe (GOP) cache |
| `src/live.rs` | ffmpeg MJPEG transcoder for the dashboard |
| `src/recorder.rs`, `src/ts.rs`, `src/storage.rs` | Recording state machine, MPEG-TS muxer, files/retention |
| `src/discovery.rs` | UDP broadcast, WS-Discovery and port-sweep discovery |
| `src/web.rs` | HTTP API, MJPEG, SSE, auth, static files |
| `assets/` | The dashboard (plain HTML/CSS/JS, embedded at build time) |

### Working on the dashboard

Set `REAPER_ASSETS` to the `assets` folder. Reaper Vision then serves the UI files from disk,
so you see a change with a browser refresh instead of a rebuild:

```sh
REAPER_ASSETS=./assets cargo run
```

### Tests

```sh
cargo test
```

The suite covers:

- packet framing, both ciphers, the BcMedia parser, the MPEG-TS muxer, pre-roll and config;
- a full login → version → motion → encrypted video session against a mock Baichuan camera.

## Supported hardware

Tested against an **E1 Outdoor SE PoE**: discovery, handshake and full-AES negotiation. Most
current Reolink cameras speak the same protocol.

- **NVRs and the Home Hub**: add one camera entry per channel and set `channel`.
- **Battery cameras** (UDP-only) are not supported yet.

## Troubleshooting

| Problem | Fix |
|---|---|
| "ffmpeg was not found" | Install ffmpeg, or set `server.ffmpeg` to its full path. |
| Login rejected | Check the password in the Reolink app. Repeated failures can lock the camera for a while. |
| The picture is upside down | Open the camera, go to *Settings › Orientation* and switch on both flip and mirror. |
| H.265 clips won't play in the browser | Download them and open them in VLC, or set the main stream to H.264 in the Reolink app. |
| Nothing found when scanning | The computer must be on the same subnet as the cameras. Firewalls can block UDP 3000 replies. |

## Credits

The protocol knowledge comes from the excellent open-source work of
[neolink](https://github.com/QuantumEntangledAndy/neolink) and
[reolink_aio](https://github.com/starkillerOG/reolink_aio). Reaper Vision is not affiliated
with or endorsed by Reolink.

## License

MIT. See [LICENSE](LICENSE).
