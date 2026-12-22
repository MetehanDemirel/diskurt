# Notes for future work (AI or human)

diskurt is a Discord-like app for friends on the same Radmin VPN / LAN: voice, screen share,
webcam, text channels, DMs, files. Rust + egui (eframe 0.31), Windows only. AGPL-3.0 (some code
ported from [Fluxer](https://github.com/fluxerapp/fluxer)).

## Layout

| Path | What |
|---|---|
| `src/proto.rs` | Wire protocol (TCP frames `[u32 len][u8 kind][payload]`, JSON control msgs `C2S`/`S2C`), permissions (`channel_perms`, ported from Fluxer). Bump `VERSION` on any breaking change. |
| `src/server.rs` | Host. Persists channels/history/roles/files to `data/server/state.json` + `data/server/files/`. GOP cache for instant stream joins. Webcams are separate streams with id `user \| CAM_BIT`. Also compiled into `relay/` (headless). |
| `src/client.rs` | Connection to the host, viewers, streamers (screen + camera), remote control injection. |
| `src/video.rs` | ffmpeg encode/decode args. Screen = ddagrab/gdigrab → NVENC/AMF/QSV/x264 → FLV. Auto-restarts capture when lost (UAC secure desktop). |
| `src/peer.rs` | Contacts + P2P DMs (TCP, port 47810+), online pings every 20 s. |
| `src/remote.rs` | Remote control: SendInput with scan codes, Ctrl+Alt+Q guard. |
| `src/folder.rs` | Folder sharing: zip ≤100 MB, 7z above (receiver converts to zip). |
| `src/preview.rs`, `src/gifs.rs`, `src/net.rs` | Link unfurl (OpenGraph, Fluxer rules), KLIPY GIF search, HTTP (ureq + native-tls). |
| `src/player.rs` | In-app video player (ffmpeg → RGBA frames + f32 audio via cpal). |
| `src/ui.rs` | App state, settings pages, tray, hotkeys, update loop. |
| `src/ui/session_ui.rs` | Server UI: sidebar, chat, attachments, voice stage, PiP, message menu. Biggest file. |
| `src/ui/chat.rs` | Markdown/code rendering, composer (colour emoji overlay), link cards, search box, seek bar. |
| `src/ui/home.rs` | Left rail (home, current server, Radmin servers), People/activity, DMs. |
| `src/ui/dialogs.rs` | Confirm, channel/permission editor, server settings, host wizard, avatar cropper, forward. |
| `src/ui/viewers.rs` | Image viewer, video player UI (inline + big), stream pop-outs, remote-control notice. |
| `src/ui/emoji.rs` + `assets/emoji.tsv` | Emoji index (embedded) + Twemoji sprite sheet downloaded to `data/emoji/` at runtime. |
| `launcher/` | Tiny installer/updater (`diskurt-setup.exe` = `launcher.exe`). Win32 GDI window, no egui. |

## Install / update / release

- Installs to `%LOCALAPPDATA%\diskurt\` (`launcher.exe`, `app\diskurt.exe`, `app\ffmpeg.exe`, `data\`).
- Every start goes through `launcher.exe`: compares `app\version.txt` with
  `github.com/MetehanDemirel/diskurt/releases/latest/download/version.txt`; newer → downloads
  `diskurt-app.zip` and installs before starting (offline → starts the installed one).
  The app exe redirects to the launcher unless started with `--launched`.
- ffmpeg lives in a separate pre-release tagged `ffmpeg` (downloaded once).
- Release: bump `version` in `Cargo.toml`, then `.\build.ps1 -Publish` (builds into `target-dev/`,
  creates GitHub release `v<version>` with setup, app zip and version.txt).
- `build.ps1` without `-Publish` just builds `dist/`.

## Testing

- Server logic: build `relay/` and drive it with a protocol script (JSON frames over TCP).
  The previous one checked permissions, history, pins, remote control and persistence across restarts.
- Run a second app copy next to the installed one: set `DISKURT_DATA_DIR=<some folder>` (separate
  settings/server, skips the single-instance lock).
- Don't drive the user's mouse/keyboard for UI tests without asking — it takes over their PC.
- The user's keyboard layout is Turkish Q; SendKeys typing is unreliable, use the clipboard.

## Conventions / gotchas

- Files from egui closures: avoid borrowing `ui` inside closures passed to helpers that also take `ui`.
- Never toggle `ViewportCommand::Decorations` at runtime — Windows then draws a classic caption bar.
  The main window is borderless (custom title bar); `fix_window_styles` only adds `WS_MINIMIZEBOX`.
- Hidden windows don't run `update()`: tray actions use Win32 (`show_main`) directly.
- Avatars/banners are JPEG base64 in `UserInfo` (server limits 256 KB / 200 KB).
- Message authorship across restarts uses `uid` (stable per install), session ids reset.
- Theme colours come from `th()`; don't hard-code colours (the user notices).
- The user wants: polished Discord/Fluxer-like UI, lucide icons (not emoji glyphs) for buttons,
  right-click menus instead of rows of buttons, everything aligned, no wasted space.

## Status (end of 2026-12-22)

Published: v2.0.0, v2.1.0. Unpublished work committed locally after 2.1.0 (camera streams, markdown,
message menu, new video player, cropper, keybinds, UAC capture recovery, many UI fixes) — not yet
released; protocol `VERSION` is 7. Not yet verified on two PCs: webcam stream, remote control
keyboard in games, drag-to-move users, P2P sender progress.

Open ideas / not done: relative mouse for remote control in FPS games, message search across
history not loaded, Klipy key must be pasted by the user (Settings → Chat & Media).
The old project folder `C:\Workspace\Active\diskürt` can be deleted once the user OKs it.
