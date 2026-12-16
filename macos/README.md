# Immich Expander for macOS

[All clients](https://github.com/Jirkas-prog/immich-expander-clients) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases) · [Download 0.10.0](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-macOS.zip)

This terminal client uses CPU H.264 (libx264) on Apple Silicon and Intel Macs.
It requires Python 3.10 or later and a trusted private IPv4 LAN shared with Home Assistant.
It runs as your user, with no background installation. VideoToolbox is not used.

![macOS client illustration](../docs/macos.webp)

*Illustration with sample data.*

## Get started

Extract the full companion ZIP, open Terminal in the directory containing
`expander_macos.py` and run `python3 expander_macos.py`. On a fresh Mac the guide
asks for Home Assistant's LAN IPv4 address and confirmation. Press Enter at the
address prompt to cancel. Use `python3 expander_macos.py help` to reopen the
instructions without installing anything. For scripted setup supply
`--assistant` explicitly and replace the example address below.
When using the source repository, open `macos` and keep its sibling
`linux` in place.

```sh
python3 expander_macos.py setup --assistant 10.0.0.10
python3 expander_macos.py serve
```

Setup selects this Mac's LAN address from its route to Home Assistant. It downloads
the [official ffmpeg-over-ip 7.0.0 server](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0),
checks SHA-256, and encodes five synthetic frames before saving the configuration.
For an offline setup, append `--archive /path/to/macos-arm64-ffmpeg-over-ip-server.zip`
or use the `macos-amd64` file for Intel Python. A translated Intel Python on Apple
Silicon selects the Intel build. Run native Python for the ARM build.

Leave the serving Terminal open. In a separate private Terminal run
`python3 expander_macos.py pair` to display the reusable `VT3.` code.
Paste it into **Immich Expander → Offloading → Devices and pairing → Pair computer**.
Select the Mac, open **Connection and pairing → Test video**, then add the
Mac under **Offloading → Encoding rules**. Select a mode that includes computers
and save. Keep the pairing code out of logs and screenshots.
The client listens on TCP 5050, accepts only the configured Home Assistant IP and
uses the paired secret. Keep this port off the public internet. If macOS blocks
the binaries, stop and inspect the system message. No security override is needed
by the installer.

## Controls

Use a second Terminal in the same folder.

```sh
python3 expander_macos.py status
python3 expander_macos.py pause
python3 expander_macos.py resume
python3 expander_macos.py skip --id TRANSFER_ID
python3 expander_macos.py check
```

Pause stops new work. Wait for active transfers to finish, then press Control+C in
the serving Terminal to exit. Restart with `serve`. For a different interface,
port or job limit, stop the worker and repeat setup with the desired options,
for example `--listen 10.0.0.20 --port 5050 --max-jobs 2`. The default limit is
one job, configurable from 1 to 8. Pair again if the Mac's address or port changes.
Reserve both LAN addresses on the router to avoid changes.

## Help and troubleshooting

Run `python3 expander_macos.py help` for offline guidance.

- **Status unavailable** — Leave `serve` running in another Terminal. Use the same user account in both windows.
- **No connection** — Compare the private addresses, TCP port and firewall rule. Update the pairing after an address or port change.
- **Connected but idle** — Check both pauses, priority, job limits and the video queue. Clear the local pause with `resume`. Clear the remote pause in the add-on.
- **Encoder error** — Run `python3 expander_macos.py check` for a local five-frame test. Setup retains omitted settings for the same Home Assistant address.

## Storage and removal

The local encoder, licenses, settings and pairing key live in
`~/.immich-expander`. To uninstall, unassign and unpair the Mac in the add-on,
stop the worker and remove that private directory and the extracted ZIP contents.
The standalone `smoke-test` command downloads a temporary copy and checks x264
without generating a key, opening a listener or changing existing settings.
