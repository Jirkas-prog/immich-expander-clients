# Immich Expander for Linux

[Current downloads](https://github.com/Jirkas-prog/immich-expander-clients#readme) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

This terminal client runs on **Linux x86-64 or ARM64**, with systemd, Python 3.10+ and Immich Expander 0.9.0+ on Home Assistant. A CPU is enough. On first installation the installer tests five frames with NVIDIA NVENC, then VA-API and finally software x264. It saves the first working H.264 encoder. Each service start checks the selected encoder again.

![Linux client showing encoder and transfer status](https://raw.githubusercontent.com/Jirkas-prog/immich-expander-clients/main/store/immich-linux/preview.jpg)

*Terminal capture with sample data.*

## Install and pair

Open a terminal in the extracted folder. Run `python3 install.py --guide` for offline help. On a new machine, `sudo python3 install.py` opens the interactive setup guide. Enter the private LAN IPv4 address of Home Assistant and confirm the installation. Press Enter without typing an address to cancel. The installer finds the local address from the route to Home Assistant and checks that the service starts. Reserve both addresses on the router.

For unattended setup, supply `--assistant` explicitly. Replace the example address with your Home Assistant IPv4.

```sh
sudo python3 install.py --assistant 10.0.0.10
sudo immich-expander status
```

The installer and client use Czech on a Czech system and English otherwise. Preview Czech help with `python3 install.py --guide --lang cs`. Use `sudo python3 install.py --lang cs` to install in Czech. After installation, run `sudo immich-expander help --lang en` or `sudo immich-expander help --lang cs` to save a new language. The setting survives updates. The pairing code, command names and `status --json` output stay the same.

In a private terminal, request the reusable pairing code. Keep it out of shell logs and screenshots.

```sh
sudo immich-expander pair
```

In **Immich Expander → Offloading → Devices and pairing → Pair computer**, paste the private pairing code and name the computer. Select the device and open **Connection and pairing → Test video** to verify a one-second clip. Choose **Offloading → Encoding rules**, add this computer, choose a mode that includes computers and save the rules. An existing Windows computer can retain first priority. Permit only the configured Home Assistant source IP in the host firewall. Use a trusted LAN for media transport. The key stays in the service's private state directory during upgrades.

## Optional AI offloading

AI starts disabled. A paired Home Assistant app with AI routing can send Smart Search (`clip`), face detection (`face`) and text recognition (`ocr`) requests to this computer. The same private address, port and pairing key serve video and AI. Allow only your Home Assistant host in the firewall. The AI channel uses authenticated encryption. Keep the existing LAN restrictions for video.

1. Install Python's `cryptography` package in the interpreter used by the client. On Debian or Ubuntu use `sudo apt install python3-cryptography`. Video-only use has no new dependency.
2. Run [Immich Machine Learning](https://docs.immich.app/guides/remote-machine-learning/) locally at the same version as your Immich server. Bind its HTTP port to **127.0.0.1:13003** only. The client does not install Docker or expose this service. If following Immich's Compose instructions, replace the port mapping with `127.0.0.1:13003:3003`. Verify `curl --fail http://127.0.0.1:13003/ping` prints `pong`. Allow memory for the models in addition to the video encoder budget.
3. Choose allowed tasks and a shared AI concurrency limit from 1 to 8. Start with one. Newly enabled tasks require a matching assignment in Immich Expander. Only enable trusted devices because they receive image previews and search text.

```sh
sudo immich-expander ai --tasks clip,face,ocr --max-ai 1
sudo immich-expander ai
sudo immich-expander status
```

Use `ai --tasks ocr` to allow only text recognition, `ai --max-ai 2` to change the limit or `ai --tasks off` to disable new AI requests. Choices persist in the existing configuration and take effect on the next request. Changes leave active requests running. `pause` stops new AI and video jobs locally. The video-specific remote pause and video slot limit remain separate. Use the AI rules in Home Assistant to control assignment. For interfaces in Czech or English, add `--lang cs` or `--lang en`.

The `ai` command checks local service health. Model loading happens on first use and can take longer. If the check fails, review the container version and port. The client keeps your choices so you can retry the check. While AI is enabled, `status --json` includes `ai.tasks`, `ai.limit`, `ai.active` and `ai.completed` since worker start. Wait for active AI requests and video transfers to finish before upgrading. Disable AI in the client before stopping the local ML service.


## Help and troubleshooting

Run `immich-expander help` at any time, including before pairing.

- **Service offline** — Check `sudo systemctl status immich-expander` and `sudo journalctl -u immich-expander`. Check the LAN addresses and TCP port. Do not forward the port to the internet.
- **Paired but idle** — Inspect `sudo immich-expander status`, both pause flags, the priority order, the queue and the available slots. Use `sudo immich-expander resume` for a local pause. Clear a remote pause in the add-on.
- **Encoder failure** — Use `sudo immich-expander check`. If a driver stopped working, wait until idle and rerun the installer with `--codec auto`. Update the credential in the add-on if the encoder changed.

## Configure and update

- Choose `--codec x264` for CPU, `--codec nvenc` for NVIDIA or `--codec vaapi` for a supported driver on `/dev/dri/renderD128`. An explicit choice must pass the encoding test. Use `--codec auto` to repeat discovery.
- New installations start with one video at a time. Use `--listen "$ENCODER_LAN_IP"` to select an interface, `--port 5050` for the TCP port and `--max-jobs 2` for a local ceiling. Expander 0.12+ also sets a limit of 1–8 videos. The lower limit applies. Older add-ons use one slot.
- Before updating, run `sudo immich-expander pause` and wait for zero transfers in `sudo immich-expander status`. Run `sudo python3 install.py` from the new folder, then `sudo immich-expander resume`. Omitted settings persist. Replace the pairing code in Home Assistant if you changed the encoder, address or port.
- Use `sudo immich-expander status --json` for transfer details and `journalctl -u immich-expander` for startup errors. Add-on 0.10+ accepts `sudo immich-expander skip --id ID` with the ID from `status`. Local and Home Assistant pauses are independent.

The service starts at boot, with lower CPU priority, a 150% CPU quota and 768 MiB memory limit. Use a systemd override to change resource limits.

The installer verifies the [ffmpeg-over-ip 7.0.0 archive](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0) against its release SHA-256. The distribution contains FFmpeg with remote file I/O support. For an offline installation use `--archive /path/to/linux-amd64-ffmpeg-over-ip-server.zip`.

## Recovery

Pause new jobs and wait until all transfers finish. To take this client offline, remove it from the encoding rules and run `sudo systemctl disable --now immich-expander.service`. Keep `/etc/immich-expander.json` and the private service state in `/var/lib/immich-expander`. Rerun the installer from a verified package to restore the service with the same configuration and pairing. Check `sudo immich-expander status`, resume locally and test a video before adding the client back to the rules.
