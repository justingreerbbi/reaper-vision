<p align="center"><img src="assets/logo.svg" width="72" height="72" alt=""></p>

<h1 align="center">Reaper Vision</h1>

<p align="center"><b>See everything. Own every frame.</b><br>
An open-source, local-only NVR and control portal for Reolink cameras, written in Rust.</p>

<p align="center">
  <img src="docs/screenshots/live-grid.png" alt="Reaper Vision live grid with two cameras" width="900">
</p>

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
- **Snapshots and downloads that just work** in the app window: a full-resolution snapshot or a recording is saved to your Downloads folder, and a toast offers **Show in Finder** (or Explorer). **Save still** keeps a copy with the recordings instead.
- **Camera settings over the native protocol.** Nothing has to be enabled in the Reolink app, and changes apply instantly:
  - picture (brightness, contrast, saturation, sharpness, hue)
  - flip and mirror
  - **on-screen text**: Reolink logo watermark, camera name and date/time, each with its **position** (six places: upper left, top centre, upper right, lower left, bottom centre, lower right), a dark text background, date format and 12/24-hour clock
  - day/night mode, IR lights and the day/night switch point
  - **exposure** (auto, low noise, anti-smear), **white balance** (auto or manual red/blue gain), anti-flicker, backlight and noise reduction
  - resolution, frame rate, bitrate, H.264/H.265, **encoder profile** and **keyframe interval** for both streams
  - **record sound** (microphone in the video streams) and speaker volume
  - motion sensitivity, smart detection types and auto-tracking
  - floodlight automation and brightness
  - **the camera's own SD-card recording** (on/off, overwrite when full, post-record time)
  - **alerts sent by the camera itself**: phone push, email, FTP upload, siren on detection, and the PIR sensor on models that have one
  - device name, clock sync, and the RTSP/ONVIF/HTTP services for other apps

  Each setting appears only if the camera reports it, so the page always matches the model in front of you.
- **Low-latency live view**: about 0.1 s behind the camera on a local network.
  - a raw **API console** for any other command
- **Other camera types**: any RTSP camera, or any other stream URL ffmpeg can open (HTTP, RTMP, UDP).
- **Dashboard**:
  - A dark design that follows the [Reaper Mesh](https://reapermesh.com) design system.
  - Works on phones.
  - Optional password.
  - Updates live over Server-Sent Events.
- **One program**: a desktop app with the UI built in, which can also run as a headless server. The only runtime dependency is `ffmpeg`.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/camera-controls.png" alt="Camera view with pan/tilt pad, floodlight, siren and night vision controls"></td>
    <td width="50%"><img src="docs/screenshots/recordings.png" alt="Recordings browser with thumbnails by day"></td>
  </tr>
  <tr>
    <td><b>Camera view.</b> Pan/tilt, saved positions, auto-tracking, floodlight, siren, night vision, SD/HD, snapshot and record. (The picture is blurred here for privacy.)</td>
    <td><b>Recordings.</b> Clips by day with thumbnails, playback, download and bulk delete.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/settings-overlay.png" alt="On-screen text settings with name and date/time position"></td>
    <td width="33%"><img src="docs/screenshots/settings-image.png" alt="Exposure, white balance and image settings"></td>
    <td width="33%"><img src="docs/screenshots/settings-streams.png" alt="Video stream settings: resolution, frame rate, bitrate, codec, profile and keyframe interval"></td>
  </tr>
  <tr>
    <td><b>On-screen text.</b> Name and date/time, where they sit, logo and background.</td>
    <td><b>Picture.</b> Exposure, white balance, anti-flicker, backlight and noise reduction.</td>
    <td><b>Video streams.</b> Resolution, frame rate, bitrate, H.264/H.265, profile and keyframe interval.</td>
  </tr>
</table>

<p align="center"><img src="docs/screenshots/events.png" alt="Event timeline with motion and camera events" width="900"><br>
<b>Events.</b> Motion, AI detections, recordings and camera status in one timeline, live.</p>

The live-grid pictures above are ffmpeg test patterns added as demo cameras; the settings
are read from a real E1 Outdoor SE PoE.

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
| `src/osd.rs` | Position of the camera name and date/time on the picture |
| `src/desktop.rs` | The app window: web view, downloads and "Show in Finder" |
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

Tested against an **E1 Outdoor SE PoE** (firmware v3.1.0.5223): discovery, handshake,
full-AES negotiation, live view, controls and every setting listed above. Most current
Reolink cameras speak the same protocol.

- **NVRs and the Home Hub**: add one camera entry per channel and set `channel`.
- **Battery cameras** (UDP-only) are not supported yet.

## Troubleshooting

| Problem | Fix |
|---|---|
| "ffmpeg was not found" | Install ffmpeg, or set `server.ffmpeg` to its full path. |
| Login rejected | Check the password in the Reolink app. Repeated failures can lock the camera for a while. |
| The picture is upside down | Open the camera, go to *Settings › Orientation* and switch on both flip and mirror. |
| H.265 clips won't play in the browser | Download them and open them in VLC, or set the HD stream to H.264 under the camera's *Settings › Video streams*. |
| Where did my snapshot go? | **Snapshot** saves to your Downloads folder; click the toast to show it in Finder. **Save still** keeps it with the recordings, in `recordings/<camera>/snapshots/`. |
| Nothing found when scanning | The computer must be on the same subnet as the cameras. Firewalls can block UDP 3000 replies. |

### On-screen text positions

The native protocol stores where the camera name and the date/time sit as a pair of numbers,
`topLeftX` and `topLeftY` (message 44/45). The encoding is not documented anywhere public. On
the E1 Outdoor SE PoE each axis takes one of three values: **1** for the left or top edge,
**65536** for the right or bottom edge, and **65537** for the centre. Upper left is `1,1`,
for example, and bottom centre is `65537,65536`. This was worked out by setting each named
position through Reolink's HTTP API and reading the pair back. It agrees with public
captures from other models. If a camera does not keep a native change, Reaper Vision makes
the change through the HTTP API instead. It switches HTTP on only for that change, then
restores HTTP and the text on/off switches as they were.

## Credits

The protocol knowledge comes from the excellent open-source work of
[neolink](https://github.com/QuantumEntangledAndy/neolink) and
[reolink_aio](https://github.com/starkillerOG/reolink_aio). Reaper Vision is not affiliated
with or endorsed by Reolink.

## License

MIT. See [LICENSE](LICENSE).
