# Immich Expander clients

Use a Windows, Linux or macOS computer to encode videos for Immich. Install the [Immich Expander app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) in Home Assistant and a client on each computer that will encode videos.

## Choose a computer

<table><tr><td width="33%" align="center"><a href="windows/README.md"><img src="docs/windows.webp" alt="Windows client illustration" width="100%"><br><b>Windows</b></a></td>
<td width="33%" align="center"><a href="linux/README.md"><img src="docs/linux.webp" alt="Linux client illustration" width="100%"><br><b>Linux</b></a></td>
<td width="33%" align="center"><a href="macos/README.md"><img src="docs/macos.webp" alt="macOS client illustration" width="100%"><br><b>macOS</b></a></td></tr></table>

*Illustrations with sample data. Select your system for the setup guide.*

| Platform | Encoder | Download 0.10.0 | Setup |
| --- | --- | --- | --- |
| Windows 10/11 x64 | NVIDIA NVENC, Intel Quick Sync, AMD AMF or CPU | [Setup.exe](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64-Setup.exe) · [ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64.zip) | [Windows guide](windows/README.md) |
| Linux x86-64 or ARM64 | NVIDIA NVENC, VA-API or CPU | [Linux ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Linux.zip) | [Linux guide](linux/README.md) |
| macOS on Intel or Apple Silicon | CPU with libx264 | [macOS ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-macOS.zip) | [macOS guide](macos/README.md) |

[SHA-256 checksums](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/SHA256SUMS) · [Release 0.10.0](https://github.com/Jirkas-prog/immich-expander-clients/releases/tag/immich-expander-desktop-v0.10.0) · [Newer releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

Existing installations keep their settings and pairing. Let active videos finish before installing an update. Use **Help** in Windows or the `help` command on Linux and macOS for offline instructions.

## Pair and verify

1. Follow the platform guide to install the client. Keep its pairing code private.
2. In **Immich Expander → Offloading → Devices and pairing → Pair computer**, name the computer and enter the code.
3. Run **Test connection** and **Test video**. Assign the computer under **Offloading → Encoding rules** and save its priority.

Use a trusted private network. Allow only the Home Assistant host to reach the encoder port. Keep the serving terminal open on macOS.

## Development

Run these checks from this repository's root. The Windows build needs Rust MSVC and Visual Studio C++ Build Tools. Python tests require Python 3.10 or later.

```powershell
cargo test --locked --release --manifest-path windows/Cargo.toml
cargo test --locked --release --manifest-path windows/Cargo.toml receive_activity_from_paired_addon -- --ignored
cargo build --locked --release --manifest-path windows/Cargo.toml
```

```sh
python3 -m unittest discover -s linux -v
python3 -m unittest discover -s macos -v
```

The Linux and Windows protocol tests use a local reference copy of the app's polling code in [tests/reference](tests/reference/monitor.py). Refresh it when the wire protocol changes. The macOS client shares [expander.py](linux/expander.py) with Linux. The macOS ZIP includes this file alongside its launcher.

The [desktop workflow](.github/workflows/immich-expander-desktop.yml) tests the clients and publishes platform packages when `windows/RELEASE` changes on `main`. Keep the version in the Cargo manifest and lockfile in sync. The original 0.9.3 is excluded from publication. After a new release, verify its assets before updating the pinned download links here and in the Home Assistant app.
