# diskurt

Voice chat, screen sharing, text channels and file sharing for friends on the same [Radmin VPN](https://www.radmin-vpn.com/) network. One person hosts; everyone else joins. No accounts, no cloud.

Windows 10/11 only.

## Install

Download `diskurt-setup.exe` from [Releases](../../releases) and run it. It installs to `%LOCALAPPDATA%\diskurt` and updates itself when you launch it.

## Build

Requires Rust (stable) and CMake.

```
cargo build --release
```

`build.ps1` builds and packages a release.

## License

AGPL-3.0-or-later. Parts of the interface are adapted from [Fluxer](https://github.com/fluxerapp/fluxer) (AGPL-3.0). Emoji graphics are [Twemoji](https://github.com/twitter/twemoji) (CC-BY 4.0).
