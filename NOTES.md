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
| `src/ui.rs` | App state, theme engine (presets, gradients, background picture, custom palettes), shared widgets (`menu_item`, `toggle_row`, `segment`), settings pages, tray, hotkeys, update loop. |
| `src/appaudio.rs` | Stream sound, Discord-style: every app playing sound captured on its own (process loopback, include mode) and mixed; voice apps and audio routers (Sonar, Voicemeeter, Discord…) are skipped, an app that's only loud while you talk is dropped (leak detector). `--selftest-apps`, `--selftest-mix` diagnose it. |
| `src/hotkeys.rs` | Global shortcuts on their own thread (Ctrl+Shift+M/D, bound stream/camera/leave/pop-out keys). |
| `src/campreview.rs` | Webcam preview for Settings → Camera (local ffmpeg, nothing sent). |
| `src/ui/editor.rs` | Image editor (viewer → Edit): pen, blur, crop, text (ab_glyph + SF Pro Bold), emoji stamps; copy or send to chat. |
| `src/startup.rs` | Crash log + message box, startup.log, OpenGL/DirectX renderer with automatic fallback (marker file `data/starting`), 20 s watchdog, `--safe`. The launcher waits 25 s and offers safe mode if the app dies. |
| `src/ui/search.rs` | Message search: from:/mentions:/has:/in: filters, results panel. |
| `src/taskbar.rs` | Voice indicator in the **tray** icon (white idle, green talking, red muted) — background thread, `Shell_NotifyIconW(NIM_MODIFY)` on tray-icon's hidden window. Art in `icon.rs::tray_voice_rgba`. |
| `src/ui/session_ui.rs` | Server UI: sidebar, chat, attachments, voice stage, PiP, message menu. Biggest file. |
| `src/ui/chat.rs` | Markdown/code rendering, composer (colour emoji overlay), link cards, search box, seek bar. |
| `src/ui/home.rs` | Left rail (home, current server, Radmin servers), People/activity, DMs. |
| `src/ui/dialogs.rs` | Confirm, channel/permission editor, server settings, host wizard, avatar cropper, forward. |
| `src/ui/viewers.rs` | Image viewer, video player UI (inline + big), stream pop-outs, remote-control notice. |
| `src/ui/emoji.rs` + `assets/emoji.tsv` | Emoji index (embedded) + Apple 64 px sheet (emoji-datasource-apple) downloaded to `data/emoji/apple-64.png`; each emoji is cut out, premultiplied and Lanczos-scaled to the exact pixel size it's drawn at (GPU sampling of the sheet looked rough). |
| `assets/fonts/` | SF Pro Display Regular / Medium (= "semibold" family) / Bold (= "bold"). Segoe UI is only a fallback. |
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

## UI conventions (2.3)

- Discord look: 72 px rail + 240 px sidebar, 48 px headers (sidebar and chat bottom lines meet), floating user
  panel (`user_panel`) over rail + sidebar, Discord type scale in `ui::ts` (16 px messages).
- Context menus use `menu_item` / `menu_sep` / `menu_frame` (accent hover). Settings use `toggle_row` and `segment`.
- Never call GetWindowText on our own process's windows: it sends WM_GETTEXT to other threads' hidden windows
  (GPU drivers, wgpu) and can deadlock before the first frame (blank window). Use InternalGetWindowText.
- Nothing slow may run before the first frame (firewall UAC, first ffmpeg run): background threads.
- egui runs ONE pass per frame (`max_passes = 1`): its discard pass replayed clicks, toggling things twice.
- Main-window fullscreen is done by hand (`ui::win_fullscreen`): winit's makes Windows draw a classic caption bar.
- Downloads live in `data/cache` (2 GB, oldest first), reused across sessions when the size matches.
- Faint tints (hover, mention): mix into `th().bg` with `lerp_to_gamma`; egui blends low-alpha fills much brighter
  than expected (`from_rgba_unmultiplied` especially).
- Inline emoji reserve a slot with `LayoutJob` leading space (`chat::emoji_slot`) so copying text stays clean.
- Default theme is Classic Dark; `settings_rev` migrations run once in `Settings::load`.

## Testing

- Server logic: build `relay/` and drive it with a protocol script (JSON frames over TCP).
  The previous one checked permissions, history, pins, remote control and persistence across restarts.
- Run a second app copy next to the installed one: set `DISKURT_DATA_DIR=<some folder>` (separate
  settings/server, skips the single-instance lock).
- Don't drive the user's mouse/keyboard for UI tests without asking — it takes over their PC.
- Screenshots without input: `DISKURT_UI_STATE=menu:4,hover:4,picker,profile:2,settings:appearance,home,dm,join:3,voice:3`
  opens those states once the session loads; capture with `PrintWindow` (DPI-aware). Posted mouse messages don't work.
- `diskurt --selftest-loopback out.txt` plays a quiet tone from diskurt itself and reports the captured peak
  (≈0 = diskurt is excluded from stream sound). `--render-voice-icons <dir>` writes the tray icon frames.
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

Published: v2.0.0, v2.1.0, v2.3.0 (2.2 was folded into 2.3), v2.3.1, v2.3.2, v2.3.3. Protocol `VERSION` is 7.
2.3: Discord-fidelity redesign, SF Pro, Apple emoji, theme engine, tray voice indicator, fullscreen stage
auto-hide, minimal remote-control notices, stream-sound echo guard (process loopback excludes diskurt; when it
can't, stream sound stays off unless "Old Windows" full capture is enabled; shared sound is also ducked while
the streamer talks, which covers mic monitoring / sidetone leaking into the capture).
Not yet verified on two PCs: webcam stream, remote control keyboard in games, drag-to-move users, P2P sender
progress, the echo guard on the friend's setup.

Open ideas / not done: relative mouse for remote control in FPS games, message search across
history not loaded, Klipy key must be pasted by the user (Settings → Chat & Media).
The old project folder `C:\Workspace\Active\diskürt` can be deleted once the user OKs it.
