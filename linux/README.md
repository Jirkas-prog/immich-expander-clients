# Immich Expander for Linux

[Current downloads](https://github.com/Jirkas-prog/immich-expander-clients#readme) · [Český návod](https://github.com/Jirkas-prog/immich-expander-clients/blob/main/README.cs.md) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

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
