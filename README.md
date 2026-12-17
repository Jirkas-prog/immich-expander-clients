# Immich Expander clients

**English** · [Čeština](README.cs.md) · [All desktop apps](https://github.com/Jirkas-prog/Jirkas-prog/blob/main/desktop.md) · [Author](https://github.com/Jirkas-prog)

Use a Windows, Linux or macOS computer to encode videos for Immich. Install the [Immich Expander app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) in Home Assistant and a client on each computer that will encode videos.

## Choose a computer

<table><tr><td width="33%" align="center"><a href="windows/README.md"><img src="store/immich-windows/preview.jpg" alt="Windows client settings" width="100%"><br><b>Windows</b></a></td>
<td width="33%" align="center"><a href="linux/README.md"><img src="store/immich-linux/preview.jpg" alt="Linux terminal status" width="100%"><br><b>Linux</b></a></td>
<td width="33%" align="center"><a href="macos/README.md"><img src="store/immich-macos/preview.jpg" alt="macOS terminal status" width="100%"><br><b>macOS</b></a></td></tr></table>

*Select a system for the setup guide. [Screenshots use sample data.](docs/previews.md)*

| Platform | Encoder | Download 0.10.0 | Setup |
| --- | --- | --- | --- |
| Windows 10/11 x64 | NVIDIA NVENC, Intel Quick Sync, AMD AMF or CPU | [Setup.exe](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64-Setup.exe) · [ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64.zip) | [Windows guide](windows/README.md) |
| Linux x86-64 or ARM64 | NVIDIA NVENC, VA-API or CPU | [Linux ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Linux.zip) | [Linux guide](linux/README.md) |
| macOS on Intel or Apple Silicon | CPU with libx264 | [macOS ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-macOS.zip) | [macOS guide](macos/README.md) |

[SHA-256 checksums](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/SHA256SUMS) · [Release 0.10.0](https://github.com/Jirkas-prog/immich-expander-clients/releases/tag/immich-expander-desktop-v0.10.0) · [Newer releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

## Install and choose a language

Check the download against `SHA256SUMS`. Extract ZIP files into a new folder. Linux and macOS require Python 3.10 or later. Their terminal language follows the environment until you save a choice with `--lang cs` or `--lang en` in version 0.10.1 or later.

- **Windows** — Run Setup as the Windows user who will encode videos. Choose English or Czech and follow the hardware and network checks. Change the language in **Settings → General**. The ZIP includes a PowerShell installer.
- **Linux** — On a systemd host, open a terminal in the extracted folder. Read `python3 install.py --guide`, then run `sudo python3 install.py --lang en`. After installation use `sudo immich-expander help --lang cs` to switch to Czech.
- **macOS** — Run `python3 expander_macos.py setup --lang en` as your regular user. Start `python3 expander_macos.py serve` and leave that terminal open. Run `python3 expander_macos.py help --lang cs` in another terminal for Czech.

## Pair and verify

1. Follow the platform guide to install the client. Keep its pairing code private.
2. In **Immich Expander → Offloading → Devices and pairing → Pair computer**, name the computer and enter the code.
3. Run **Test connection** and **Test video**. Assign the computer under **Offloading → Encoding rules** and save its priority.

If the computer connects but receives no work, check both pause controls, its job limit and the queue in Immich. Open **Help** on Windows or use the terminal client's `help` command for offline troubleshooting.

## Update, restore or remove

Pause new work and wait for active transfers to finish. Keep the previous verified package and a private backup of the settings and pairing data. Quit the Windows client from the tray and rerun Setup under the same account. On Linux rerun the installer, then resume the service's work with `sudo immich-expander resume`. On macOS stop the worker with Control+C and run `serve` from the new folder. Check the connection and a sample video before assigning work again.

To roll back, repeat these steps with the previous package. To retire a computer, remove it from the encoding rules and unpair it first. Follow the [Windows](windows/README.md), [Linux](linux/README.md) or [macOS](macos/README.md) guide to stop it and decide whether to retain local settings.

## Network and terms of use

Use the client only for media you have permission to process. Paired computers receive the input stream and can see file names and paths. Keep the code private and restrict the encoder port to Home Assistant on a trusted network. Never forward the port from the public internet.

The encoder uses [ffmpeg-over-ip 7.0.0](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0) and FFmpeg. Keep the license notices supplied with those components. The repository does not grant a separate open-source license for the client code.

[Changes by version](CHANGELOG.md) · [Project catalog](https://github.com/Jirkas-prog/Jirkas-prog/blob/main/catalog.md)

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
