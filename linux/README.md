# Immich Expander for Linux

With add-on 0.10.0 or later, run `sudo immich-expander skip` to skip this computer's current conversion. To select a specific transfer, copy its ID from `status` and use `sudo immich-expander skip --id ID`.

Terminal encoder for the Immich Expander Home Assistant app (0.9.0+). Expander 0.12+ sets a limit of 1–8 simultaneous videos through authenticated pairing. Older add-ons use one slot. To set a lower ceiling on the computer, add `"max_jobs": 2` to `/etc/immich-expander.json` and restart the encoder service when idle. Linux offers VA-API on `/dev/dri/renderD128` or software encoding with libx264. The service tests the selected encoder on real frames before taking jobs.

On a systemd host with Python 3.10+ and a working VA-API driver, run the installer from this directory. The first address belongs to the Linux computer, the second to Home Assistant. Reserve the computer's address on the router so its pairing continues to work.

```sh
sudo python3 install.py --listen "$ENCODER_LAN_IP" --assistant "$HOME_ASSISTANT_LAN_IP" --codec vaapi
sudo immich-expander status
sudo immich-expander pair
```

In **Immich Expander → Pairing → Pair computer**, paste the private pairing code and name the computer. **Test video** sends a one-second clip, reads the returned MP4 and verifies all twelve frames. Choose **Offloading → Video encoding**, add the computer at the desired priority and save. An existing Windows computer can retain first priority. The Linux client accepts requests only from the configured Home Assistant IP. Permit that source IP to reach the configured TCP port in the host firewall. Use a trusted LAN for media transport. The key stays in the service's private state directory during upgrades.

Use `sudo immich-expander status --json` for current transfers, elapsed time, ETA, throughput and history. Use `sudo immich-expander pause` to finish active work, and `sudo immich-expander resume` to accept work again. The pause in Home Assistant is independent. Use `journalctl -u immich-expander` for startup errors. For software-only hosts choose `--codec x264`. The service starts at boot, with lower CPU priority, a 150% CPU quota and 768 MiB memory limit. Use a systemd override to change resource limits.

The installer verifies the [ffmpeg-over-ip 7.0.0 archive](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0) against its release SHA-256. The distribution contains FFmpeg with remote file I/O support. For an offline installation use `--archive /path/to/linux-amd64-ffmpeg-over-ip-server.zip`.
