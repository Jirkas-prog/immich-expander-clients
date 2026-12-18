# Immich Expander clients

[All desktop apps](https://github.com/Jirkas-prog/Jirkas-prog/blob/main/desktop.md) · [Author](https://github.com/Jirkas-prog)

Use your computer to encode videos for Immich. You can also [offload smart search, face detection and OCR](#optional-ai-offloading) to trusted computers. Install the [Immich Expander app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) in Home Assistant and a client on each computer.

## Choose a computer

<table><tr><td width="33%" align="center"><a href="windows/README.md"><img src="store/immich-windows/preview.jpg" alt="Windows client settings" width="100%"><br><b>Windows</b></a></td>
<td width="33%" align="center"><a href="linux/README.md"><img src="store/immich-linux/preview.jpg" alt="Linux terminal status" width="100%"><br><b>Linux</b></a></td>
<td width="33%" align="center"><a href="macos/README.md"><img src="store/immich-macos/preview.jpg" alt="macOS terminal status" width="100%"><br><b>macOS</b></a></td></tr></table>

*Select a system for the setup guide. [Screenshots use sample data.](docs/previews.md)*

| Platform | Encoder | Download 0.10.1 | Setup |
| --- | --- | --- | --- |
| Windows 10/11 x64 | NVIDIA NVENC, Intel Quick Sync, AMD AMF or CPU | [Setup.exe](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.1/Immich-Expander-0.10.1-Windows-x64-Setup.exe) · [ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.1/Immich-Expander-0.10.1-Windows-x64.zip) | [Windows guide](windows/README.md) |
| Linux x86-64 or ARM64 | NVIDIA NVENC, VA-API or CPU | [Linux ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.1/Immich-Expander-0.10.1-Linux.zip) | [Linux guide](linux/README.md) |
| macOS on Intel or Apple Silicon | CPU with libx264 | [macOS ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.1/Immich-Expander-0.10.1-macOS.zip) | [macOS guide](macos/README.md) |

[SHA-256 checksums](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.1/SHA256SUMS) · [Release 0.10.1](https://github.com/Jirkas-prog/immich-expander-clients/releases/tag/immich-expander-desktop-v0.10.1) · [Newer releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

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

## Optional AI offloading

Requires **desktop client 0.11.0** and **Immich Expander 0.21.0** or later. AI starts off. Video encoding works without Docker or a machine learning service.

Only assign computers you trust with **image previews and search text**. The app and client authenticate and encrypt AI requests and replies using AES-GCM (`IXA1`) on the existing pairing port. Restrict that port to Home Assistant. The client calls Immich Machine Learning over local HTTP. Keep the service off the LAN and the public internet.

### 1. Start the local service

On each participating computer, use Docker with Linux containers. **Match the image version to your Immich server**, including after upgrades. The examples below use Immich 3.2.2. Run just one command per computer.

For CPU processing on Windows, Linux or macOS, run this in PowerShell or a terminal.

```sh
docker run -d --name immich-expander-ml --restart unless-stopped -p 127.0.0.1:13003:3003 -v immich-expander-models:/cache ghcr.io/immich-app/immich-machine-learning:v3.2.2
```

For NVIDIA acceleration on a Windows or Linux computer with GPU support in Docker, use the CUDA image.

```sh
docker run -d --name immich-expander-ml --restart unless-stopped --gpus all -p 127.0.0.1:13003:3003 -v immich-expander-models:/cache ghcr.io/immich-app/immich-machine-learning:v3.2.2-cuda
```

On that computer, open `http://127.0.0.1:13003/ping` and check for `pong`. If the service is unavailable, check `docker logs immich-expander-ml` and the port mapping. The first request can take longer while the service downloads and loads models. The named volume keeps downloaded models across container upgrades.

### 2. Choose tasks on the computer

Pair the computer first. Allow only the tasks you need. The shared AI limit is **1 to 8** concurrent requests across all three tasks on this computer. Start with one. AI and video slots are independent. Leave enough memory for both.

| Client | Enable smart search (`clip`), face detection (`face`) and text recognition (`ocr`) |
| --- | --- |
| Windows | Open **AI offloading**, enable the task switches and set **Shared AI limit** to 1. |
| Linux | Install Python's `cryptography` package for the service interpreter, then run `sudo immich-expander ai --tasks clip,face,ocr --max-ai 1`. |
| macOS | Install `cryptography` in the same Python environment as the worker, then run `python3 expander_macos.py ai --tasks clip,face,ocr --max-ai 1`. |

For one task, use its switch or pass just its name, for example `--tasks ocr`. See the [Linux](linux/README.md) and [macOS](macos/README.md) guides for dependency and service checks.

### 3. Route requests from Home Assistant

1. Open **Immich Expander → Offloading → AI tasks → Task settings**. Assign computers in priority order to the parallel or backup group. Set a limit for this task on each computer. Save the rules and turn on the task. Repeat for each task you want to offload.
2. In **Encoding rules**, connect a dedicated Immich API key with exactly `adminConfig.read` and `adminConfig.update`. Allow changes to Immich. Keep the key in the Home Assistant app.
3. Return to **AI tasks**, select **Connect Immich** and confirm the change to the machine learning URLs. Run a smart search or start a matching job in Immich. Check the active and completed requests on the task card.

Keep the original Immich Machine Learning service running. It handles tasks you leave off and takes over when no assigned computer is available. Face grouping stays on the server.

### Stop or undo AI offloading

Disable the task switches on Windows or run `sudo immich-expander ai --tasks off` on Linux or `python3 expander_macos.py ai --tasks off` on macOS. Wait for active requests to finish before running `docker stop immich-expander-ml`. To restart the container, use `docker start immich-expander-ml`. To return all AI work to Immich, select **Restore original URLs** in **AI tasks** before removing the Home Assistant app or revoking its key.

## Update, restore or remove

Pause new work and wait for active transfers to finish. Keep the previous verified package and a private backup of the settings and pairing data. Quit the Windows client from the tray and rerun Setup under the same account. On Linux rerun the installer, then resume the service's work with `sudo immich-expander resume`. On macOS stop the worker with Control+C and run `serve` from the new folder. Check the connection and a sample video before assigning work again.

To roll back, repeat these steps with the previous package. To retire a computer, remove it from the AI and video rules and unpair it first. Follow the [Windows](windows/README.md), [Linux](linux/README.md) or [macOS](macos/README.md) guide to stop it and decide whether to retain local settings.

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
python3 -m pip install cryptography
python3 -m unittest discover -s linux -v
python3 -m unittest discover -s macos -v
```

The Linux and Windows protocol tests use a local reference copy of the app's polling code in [tests/reference](tests/reference/monitor.py). Refresh it when the wire protocol changes. The macOS client shares [expander.py](linux/expander.py) with Linux. The macOS ZIP includes this file alongside its launcher.

The [desktop workflow](.github/workflows/immich-expander-desktop.yml) tests the clients and publishes platform packages when `windows/RELEASE` changes on `main`. Keep the version in the Cargo manifest and lockfile in sync. The original 0.9.3 is excluded from publication. After a new release, verify its assets before updating the pinned download links here and in the Home Assistant app.
