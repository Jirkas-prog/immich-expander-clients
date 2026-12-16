# Immich Expander for Windows

A Rust desktop client for a Windows 10/11 x64 computer with an NVIDIA GPU. It runs in the notification area and accepts Immich video encoding jobs according to your network preferences. Immich controls resolution and bitrate. Home Assistant assigns videos by available capacity and priority. The Encoder page can set a lower local limit without interrupting existing transfers.

## Install

Extract the Windows package and run `install.ps1` in Windows PowerShell. The installer uses your Windows account and creates **Start → Immich Expander**. The prebuilt package needs no Rust toolchain. To install from this source directory, install Rust for Windows MSVC and the Visual Studio C++ Build Tools, then run the same script. It builds with the committed Cargo lockfile and verifies the ffmpeg-over-ip 7.0.0 archive before installation.

Existing Video Tunnel installations keep their DPAPI-protected pairing credential, trusted network, encoding preference and startup choice. Finish any active conversion before updating. On first open, choose English or Czech. You can change this later in **App settings**.

## Desktop controls

With Immich Expander 0.10.0 or later, **Encoder → Video progress → Skip video** asks Home Assistant to cancel that transfer. The router discards its temporary output, records **Skipped** in history and lets Immich continue.

- **Encoder** shows encoder readiness, verified Home Assistant contact, running video conversions, and tunnel throughput received and sent by this PC. Pause or resume encoding and run a five-frame H.264 NVENC test.
- **Video progress**, under Encoder, shows the source file, processed time, and percentage when duration is available. The table reports videos/min and realtime encoding speed over 1, 5, 10, 30 and 60 minutes, including idle time. Before a full window is available it uses the displayed observation time. Install Home Assistant add-on 0.7.0 or later for these readings.
- **Finish jobs and pause** lets existing streams (including the result upload) drain and refuses new jobs. The encoder shows when it is safe to shut down. Resume on this PC for a local pause, or in Pairing for a pause requested by Home Assistant.
- During conversion the encoder displays elapsed time and an estimate based on that video's recent processing speed. **Conversion history** shows the last 15 relevant outcomes, computer, duration, fallback attempts and actual sizes of the original and the web copy. These details require Home Assistant add-on 0.8.0 or later.
- **Pairing** copies this computer’s pairing code. Paste it under **Pairing** in the Home Assistant add-on. Assign the computer under **Offloading → Video encoding**. Treat the code as a credential. An existing pairing still works after upgrading at the same address.
- **Network** sets the Windows network profile or router MAC used to recognize home, the listening port and the Raspberry Pi’s Tailscale IPv4. Home-only mode waits for a matching profile or gateway. Its optional five-minute override accepts only the configured Pi. For permanent access over Tailscale, turn off home-only mode and save the Pi’s Tailscale address. For direct LAN access, leave the Tailscale field empty and reserve both machines’ LAN addresses in DHCP.
- **Network → Windows Firewall** shows the Raspberry Pi address, this PC’s listening address, the TCP port and the rule’s state. For a direct LAN connection, enter the Pi’s LAN address first. **Open for Raspberry Pi** saves an inbound rule for the installed encoder on the Windows Private profile. Windows asks for administrator approval. **Close port** blocks this application's port and can interrupt a running transfer. **Refresh** reads the rule again. The firewall rule survives sign-out, restarts and client updates at the same installation path. Close the old rule before changing addresses or ports.
- **App settings** selects the language and whether to start in the notification area at Windows sign-in. Close the window to keep the encoder running. One desktop client owns the encoder across Windows sessions. Opening it again in the same session restores the existing window. Left-click the tray icon or launch it again from Start to reopen it. Choose **Quit** in the tray menu to exit.

## Verify

`cargo test --release --locked` runs the network policy, credential and migration-format tests. Run `VideoTunnel.exe --diagnose` from PowerShell with output piped to `Out-String` for current policy and endpoint information. Use the GUI GPU test or `VideoTunnel.exe --gpu-check` beside the installed FFmpeg binaries. To test reopening and concurrent launches on the interactive Windows desktop, set `EXPANDER_INTERACTIVE_EXE` to the installed executable and run `cargo test --release --test window_lifecycle -- --ignored`. This opens the client, closes it to the tray, launches it six times, and exercises the tray click callback. Rates measure FFmpeg tunnel bytes. Status polling is excluded. Connection checks do not count as active video conversions. Home Assistant contact expires after 18 seconds without an authenticated status exchange.

To remove the client, turn off startup in **App settings**, quit from the tray, and delete the app’s Start Menu shortcut and installation directory. The pairing credential and preferences remain under `HKCU\Software\VideoTunnel`. Remove that key only if you intend to forget this computer’s pairing.
