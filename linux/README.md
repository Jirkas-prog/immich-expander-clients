# Immich Expander for Linux

[All clients](https://github.com/Jirkas-prog/immich-expander-clients) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases) · [Download 0.9.3](https://github.com/Jirkas-prog/home-assistant-addons/releases/download/immich-expander-desktop-v0.9.3/Immich-Expander-0.9.3-Linux.zip)

This terminal client runs on **Linux x86-64 or ARM64**, with systemd, Python 3.10+ and Immich Expander 0.9.0+ on Home Assistant. A CPU is enough. On first installation the installer tests five frames with NVIDIA NVENC, then VA-API and finally software x264. It saves the first working H.264 encoder. Each service start checks the selected encoder again.

![Linux client illustration](../docs/linux.webp)

*Illustration with sample data.*

## Install and pair

Run these commands from the extracted Linux client folder. Enter Home Assistant's private LAN IPv4 address when prompted. The installer finds the local address through the network route to Home Assistant and checks that the service starts. Reserve this PC's address on the router so its pairing continues to work.

```sh
read -r -p "Home Assistant LAN IPv4: " HOME_ASSISTANT_LAN_IP
sudo python3 install.py --assistant "$HOME_ASSISTANT_LAN_IP"
sudo immich-expander status
sudo immich-expander pair
```

In **Immich Expander → Pairing → Pair computer**, paste the private pairing code and name the computer. **Test video** sends a one-second clip, reads the returned MP4 and verifies all twelve frames. Choose **Offloading → Video encoding**, add the computer at the desired priority and save. An existing Windows computer can retain first priority. The Linux client accepts requests only from the configured Home Assistant IP. Permit that source IP to reach the configured TCP port in the host firewall. Use a trusted LAN for media transport. The key stays in the service's private state directory during upgrades.

## Configure and update

- Choose `--codec x264` for CPU, `--codec nvenc` for NVIDIA or `--codec vaapi` for a supported driver on `/dev/dri/renderD128`. An explicit choice must pass the encoding test. Use `--codec auto` to repeat discovery.
- New installations start with one video at a time. Use `--listen "$ENCODER_LAN_IP"` to select an interface, `--port 5050` for the TCP port and `--max-jobs 2` for a local ceiling. Expander 0.12+ also sets a limit of 1–8 videos. The lower limit applies. Older add-ons use one slot.
- Before updating, run `sudo immich-expander pause` and wait for zero transfers in `sudo immich-expander status`. Run `sudo python3 install.py` from the new folder, then `sudo immich-expander resume`. Omitted settings persist. Replace the pairing code in Home Assistant if you changed the encoder, address or port.
- Use `sudo immich-expander status --json` for transfer details and `journalctl -u immich-expander` for startup errors. Add-on 0.10+ accepts `sudo immich-expander skip --id ID` with the ID from `status`. Local and Home Assistant pauses are independent.

The service starts at boot, with lower CPU priority, a 150% CPU quota and 768 MiB memory limit. Use a systemd override to change resource limits.

The installer verifies the [ffmpeg-over-ip 7.0.0 archive](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0) against its release SHA-256. The distribution contains FFmpeg with remote file I/O support. For an offline installation use `--archive /path/to/linux-amd64-ffmpeg-over-ip-server.zip`.
