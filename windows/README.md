# Immich Expander for Windows

[All clients](https://github.com/Jirkas-prog/immich-expander-clients) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

Immich Expander runs in the notification area on Windows 10/11 x64. Home Assistant assigns videos by priority and available capacity. This PC decides when to accept work and which GPU or CPU encoder to use. Immich controls the output codec, resolution and bitrate.

![Windows client settings](../store/immich-windows/preview.jpg)

*Settings screen with sample data.*

## Install

Download the Windows x64 installer from the [client download guide](https://github.com/Jirkas-prog/immich-expander-clients#readme) and run it under your own Windows account. The installer includes the encoder, verifies the files and creates a Start menu shortcut. No NVIDIA card, Rust installation or separate FFmpeg download is required. The graphical interface needs a working OpenGL graphics driver. This build targets Windows 10 and 11 on x86-64.

1. Choose English or Czech. **Setup guide → Hardware** runs local test encodes. Leave H.264 on Auto or select a verified encoder. A new computer starts with one concurrent video.
2. In **Network**, enter your Home Assistant host’s private IPv4 address without a port. Choose its network or use its Tailscale address. The wizard restricts new connections to that host.
3. Under **Pairing**, copy the private pairing code and paste it into **Immich Expander → Offloading → Devices and pairing → Pair computer** in your Home Assistant. If needed, allow only that host under **Windows Firewall** in the client. This requires Windows administrator approval.
4. Wait for the verified connection, then select **Finish setup**. Assign the PC in **Offloading → Encoding rules** and test one video from **Devices and pairing**.

Each Windows account creates its own random pairing secret. Share the installer only. The pairing code contains a secret that persists when you copy it again. Paste it only into your own add-on and remove it from clipboard history after use.

### Setup guide and Help

On a new Windows account, the guide opens even when Windows starts the client in tray mode. **Set up later** keeps saved settings and returns to the encoder. Choose **Resume setup guide** on the encoder page or open **Help** in the sidebar. If you already saved a network, the unfinished guide returns to pairing when the client restarts. Completed installations keep their settings and ordinary tray startup.

**Help** works offline in English and Czech. Expand a topic to open the relevant controls. For a failed connection, check the selected network, Home Assistant address and Windows Firewall before copying a new code. The client waits for the correct listener before offering a pairing code. Keep the encoder port closed on your internet router.

Before changing network settings, choose **Finish jobs and pause** and wait for active transfers to finish. When saving a LAN connection, enter the specific Home Assistant IPv4 address. The client still reads older settings without a saved host. The next network edit requires one.

### Alternative installation and development

Extract the Windows ZIP and run `install.ps1` in Windows PowerShell. To build from source, install Rust for Windows MSVC and Visual Studio C++ Build Tools. Run `package.ps1` to build an EXE and ZIP with SHA-256 files, or `install.ps1` for direct installation. Both use the committed Cargo lockfile and verify the ffmpeg-over-ip 7.0.0 archive.

Existing Video Tunnel installations keep their DPAPI-protected pairing credential, trusted network, encoding preference and startup choice. Finish any active conversion before updating. On first open, choose English or Czech. You can change this later in **Settings → General**.

The installer places two executables beside the tunnel server. The local `ffmpeg.exe` wrapper reads the saved device selection for each new conversion and passes the translated arguments to the bundled `ffmpeg-real.exe`. Keep both files together and use the installer for updates.

## AI offloading

The optional **AI offloading** page has separate switches for smart search, face detection and OCR. All three are off initially, including after an upgrade. Pair the PC first. Install the [official Immich machine learning service](https://docs.immich.app/guides/remote-machine-learning/) separately, matching the server version. In its Docker Compose file publish only `127.0.0.1:13003:3003`. Keep that service private. The desktop client checks its health automatically and forwards approved requests to it over loopback.

Enable the desired tasks here and assign them to this PC in the Home Assistant app. The shared AI limit is separate from the video limit. Start at one and raise it after checking available memory. Turning a task off stops new requests and lets admitted work finish. Network, idle and pause settings apply to new requests. FFmpeg resource limits do not apply to the AI container. The local charts and counts reset on exit.

The paired add-on sends encrypted previews or search text over the existing companion port. The client does not store those requests on disk. Keep the paired PC and its local service trusted. Disable all three switches to stop accepting new AI requests without changing video settings or pairing.

## Settings

### Hardware

The client detects hardware at startup. Open **Settings → Hardware** to see the processors, physical cores, logical processors and graphics adapters. The client tests H.264, HEVC and AV1 by encoding short synthetic clips with the installed FFmpeg. Run detection again after a graphics driver or hardware change.

Choose a supported device for each **output** codec. **Automatic** tries NVIDIA NVENC, Intel Quick Sync, AMD AMF and CPU in that order, using the first device that passed the test. If a selected H.264 device becomes unavailable, choose Automatic or another working encoder to resume accepting jobs.

The current Home Assistant offloading route sends H.264 jobs. For example, an HEVC original converted to H.264 uses the H.264 selection. The HEVC and AV1 settings apply when the client receives those output formats.

By default all H.264 jobs use the primary selection. Choose an additional device to run overlapping H.264 conversions on it while the primary is busy. This requires at least two concurrent jobs on both this PC and the Home Assistant assignment. Each video runs on one device. The client saves device choices automatically and applies them to new conversions.

### Performance & idle

Open **Settings → Performance & idle** to change the local resource limits. Changes save automatically. The defaults allow all available cores, 100% CPU, 100% GPU and encoding during active use.

- **CPU** sets a Windows CPU budget shared by the encoder processes on this PC. The physical core limit keeps the logical processors that belong to each selected core together.
- **GPU** sets a soft target for the client’s busiest video encoding engine. The client adjusts how long hardware encoders run each second. Short peaks can exceed the target. When Windows lacks video encoding counters, the percentage controls the fraction of time the encoders run. Other applications can still use the GPU.
- **Idle** uses elapsed time since the last keyboard or mouse input in the Windows session. For example, set 60 seconds to accept work after one minute of inactivity. New input pauses active encoding and blocks new jobs until the delay passes again. A paused video keeps its tunnel connection and occupies a queue slot. Choose the option to finish current jobs if you want to free those slots while using the PC. A new process has a short startup grace period before it can pause.

### General

Choose the language and whether to start in the notification area at Windows sign-in. Close the window to keep the encoder running. One desktop client owns the encoder across Windows sessions. Left-click the tray icon or launch it again from Start to reopen it in the same session. Choose **Quit** in the tray menu to exit.

## Desktop controls

With Immich Expander 0.10.0 or later, **Encoder → Video progress → Skip video** asks Home Assistant to cancel that transfer. The router discards its temporary output, records **Skipped** in history and lets Immich continue.

- **Encoder** shows encoder readiness, verified Home Assistant contact, running video conversions, and tunnel throughput received and sent by this PC. The lower of the local job limit and the Home Assistant assignment controls how many jobs this PC accepts. A fresh installation allows up to eight locally. Reducing the limit lets existing transfers finish.
- **Video progress**, under Encoder, shows the source file, processed time, and percentage when duration is available. The table reports videos/min and realtime encoding speed over 1, 5, 10, 30 and 60 minutes, including idle time. Before a full window is available it uses the displayed observation time. Install Home Assistant add-on 0.7.0 or later for these readings.
- **Finish jobs and pause** lets existing streams (including the result upload) drain and refuses new jobs. The encoder shows when it is safe to shut down. Resume on this PC for a local pause, or in **Devices and pairing** for a pause requested by Home Assistant.
- During conversion the encoder displays elapsed time and an estimate based on that video's recent processing speed. **Conversion history** shows the last 15 relevant outcomes, computer, duration, fallback attempts and actual sizes of the original and the web copy. These details require Home Assistant add-on 0.8.0 or later.
- **Pairing** copies this computer’s pairing code. Paste it under **Offloading → Devices and pairing** in the Home Assistant add-on. Assign the computer under **Offloading → Encoding rules**. An existing pairing still works after upgrading at the same address.
- **Network** sets the Windows network profile or router MAC used to recognize home, the listening port and the Home Assistant host’s Tailscale IPv4. Home-only mode waits for a matching profile or gateway. Its optional five-minute override accepts only the configured host. For permanent access over Tailscale, turn off home-only mode and save the Home Assistant host’s Tailscale address. For direct LAN access, leave the Tailscale field empty and reserve both machines’ LAN addresses in DHCP.
- **Network → Windows Firewall** shows the Home Assistant address, this PC’s listening address, the TCP port and the rule’s state. For a direct LAN connection, enter the Home Assistant host’s LAN address first. **Open for Home Assistant** saves an inbound rule for the installed encoder on the Windows Private profile. Windows asks for administrator approval. **Close port** blocks this application's port and can interrupt a running transfer. **Refresh** reads the rule again. The firewall rule survives sign-out, restarts and client updates at the same installation path. Close the old rule before changing addresses or ports.

## Verify

From PowerShell in the installation directory, run `.\VideoTunnel.exe --hardware | Out-String` for a fresh hardware and codec report or `.\VideoTunnel.exe --diagnose | Out-String` for the network policy and endpoint. Rates measure FFmpeg tunnel bytes. Status polling is excluded. Connection checks do not count as active video conversions. After 18 seconds without a progress update, the last verified position remains visible while the same video sessions are active. A delayed reading cannot be skipped and has no time estimate. When part of a parallel batch changes, its previous snapshot is read-only for up to 45 seconds. A confirmed empty list or the end of the last original session clears it immediately. Display retention is bounded to 10 minutes without contact and 30 minutes per snapshot.

From the source directory, run `cargo test --release --locked` for the automated tests. To test reopening and concurrent launches on the interactive Windows desktop, set `EXPANDER_INTERACTIVE_EXE` to the installed executable and run `cargo test --release --test window_lifecycle -- --ignored`. This opens the client, closes it to the tray, launches it six times, and exercises the tray click callback.

To remove the client, turn off startup in **Settings → General**, quit from the tray, and delete the app’s Start Menu shortcut and installation directory. The pairing credential and preferences remain under `HKCU\Software\VideoTunnel`. Remove that key only if you intend to forget this computer’s pairing.
