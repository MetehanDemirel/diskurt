<div align="center">

<img src="docs/icon.png" width="96" alt="diskurt icon">

# diskurt

**Voice chat, screen sharing and text channels for friends on the same [Radmin VPN](https://www.radmin-vpn.com/) or LAN.**
One person hosts, everyone else joins. No accounts, no cloud.

<a href="https://github.com/MetehanDemirel/diskurt/releases/latest/download/diskurt-setup.exe">
  <img src="https://img.shields.io/badge/Download%20for%20Windows-diskurt--setup.exe-5865F2?style=for-the-badge&logo=windows&logoColor=white" alt="Download diskurt for Windows" height="48">
</a>

<sub>Windows 10 / 11 · installs to your user folder · updates itself</sub>

<br><br>

<img src="docs/chat.png" alt="Text channel with members and voice" width="100%">

</div>

## What you get

- **Voice channels** with noise suppression, push-to-talk or voice activity, per-person volume and a speaking ring. The tray icon turns green while your voice goes out.
- **Screen share and webcam** with hardware encoding (NVENC / AMF / QSV), PC sound, fullscreen viewing, pop-out windows and picture-in-picture.
- **Text channels** with replies, reactions, mentions, markdown, code blocks, link previews, GIFs, pins and search.
- **Files and folders**: drag anything in. Images, videos and code preview inline.
- **Direct messages** that go straight from PC to PC. No server in between.
- **Roles and permissions**, channel overwrites and moderation, like a real server.
- **Remote control**: ask to take over a friend's mouse and keyboard while they stream (they have to allow it).
- **Themes**: Discord-style presets, gradient themes, your own background picture, or a fully custom palette you can share as a code.

<img src="docs/voice.png" alt="Voice channel" width="100%">

## Getting started

1. Everyone installs [Radmin VPN](https://www.radmin-vpn.com/) and joins the same network (or sits on the same LAN).
2. Download and run **[diskurt-setup.exe](https://github.com/MetehanDemirel/diskurt/releases/latest/download/diskurt-setup.exe)**.
3. One of you clicks **Create & host a server**. Everyone else sees it on the start screen and clicks **Join**.

The launcher checks for a new version every time it starts, so everyone stays on the same build.

## Build from source

Requires Rust (stable) and CMake.

```
cargo build --release
```

`build.ps1` builds and packages a release (`-Publish` creates the GitHub release).

## License

AGPL-3.0-or-later. Parts of the interface are adapted from [Fluxer](https://github.com/fluxerapp/fluxer) (AGPL-3.0). Emoji images come from [emoji-datasource](https://github.com/iamcal/emoji-data) and are downloaded on first start. Icons are [Lucide](https://lucide.dev) (ISC).
