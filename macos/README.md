# Immich Expander for macOS

[All downloads](https://github.com/Jirkas-prog/immich-expander-clients#readme) · [Home Assistant app](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel) · [Releases](https://github.com/Jirkas-prog/immich-expander-clients/releases)

This terminal client uses CPU H.264 (libx264) on Apple Silicon and Intel Macs.
It requires Python 3.10 or later and a trusted private IPv4 LAN shared with Home Assistant.
It runs as your user, with no background installation. VideoToolbox is not used.

![Terminal capture with sample data](https://raw.githubusercontent.com/Jirkas-prog/immich-expander-clients/main/store/immich-macos/preview.jpg)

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

The client uses the terminal's language on first launch. To select Czech
explicitly, use `python3 expander_macos.py setup --lang cs`. After setup,
run `python3 expander_macos.py help --lang en` or replace `en` with `cs`
to save a new language without changing the pairing. Commands, pairing
codes and the output of `status --json` stay the same in both languages.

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

## Optional AI offloading

AI starts disabled. A paired Home Assistant app with AI routing can send Smart Search (`clip`), face detection (`face`) and text recognition (`ocr`) requests to this computer. The same private address, port and pairing key serve video and AI. Allow only your Home Assistant host in the firewall. The AI channel uses authenticated encryption. Keep the existing LAN restrictions for video.

1. Install Python's `cryptography` package in the interpreter used by the client. For a dedicated environment, run `python3 -m venv .venv`, `source .venv/bin/activate` and `python3 -m pip install cryptography`. Activate the same environment in both Terminal windows. Video-only use has no new dependency.
2. Run [Immich Machine Learning](https://docs.immich.app/guides/remote-machine-learning/) locally at the same version as your Immich server. Bind its HTTP port to **127.0.0.1:13003** only. The client does not install Docker or expose this service. If following Immich's Compose instructions, replace the port mapping with `127.0.0.1:13003:3003`. Verify `curl --fail http://127.0.0.1:13003/ping` prints `pong`. Allow memory for the models in addition to the video encoder budget.
3. Choose allowed tasks and a shared AI concurrency limit from 1 to 8. Start with one. Newly enabled tasks require a matching assignment in Immich Expander. Only enable trusted devices because they receive image previews and search text.

```sh
python3 expander_macos.py ai --tasks clip,face,ocr --max-ai 1
python3 expander_macos.py ai
python3 expander_macos.py status
```

Use `ai --tasks ocr` to allow only text recognition, `ai --max-ai 2` to change the limit or `ai --tasks off` to disable new AI requests. Choices persist in the existing configuration and take effect on the next request. Changes leave active requests running. `pause` stops new AI and video jobs locally. The video-specific remote pause and video slot limit remain separate. Use the AI rules in Home Assistant to control assignment. For interfaces in Czech or English, add `--lang cs` or `--lang en`.

The `ai` command checks local service health. Model loading happens on first use and can take longer. If the check fails, review the container version and port. The client keeps your choices so you can retry the check. While AI is enabled, `status --json` includes `ai.tasks`, `ai.limit`, `ai.active` and `ai.completed` since worker start. Wait for active AI requests and video transfers to finish before upgrading. Disable AI in the client before stopping the local ML service.


## Help and troubleshooting

Run `python3 expander_macos.py help` for offline guidance.

- **Status unavailable** — Leave `serve` running in another Terminal. Use the same user account in both windows.
- **No connection** — Compare the private addresses, TCP port and firewall rule. Update the pairing after an address or port change.
- **Connected but idle** — Check both pauses, priority, job limits and the video queue. Clear the local pause with `resume`. Clear the remote pause in the add-on.
- **Encoder error** — Run `python3 expander_macos.py check` for a local five-frame test. Setup retains omitted settings for the same Home Assistant address.

## Updates and removal

Pause new jobs, wait for all transfers to finish, then stop the worker with
Control+C. Extract the new ZIP in a separate folder. Open Terminal there,
run `python3 expander_macos.py check`, then restart with `serve`. The client
reuses the existing settings and pairing key. To go back, stop the worker
and run `serve` from the previous folder.

The local encoder, licenses, settings and pairing key live in
`~/.immich-expander`. To uninstall, unassign and unpair the Mac in the add-on,
stop the worker and remove that private directory and the extracted ZIP contents.
The standalone `smoke-test` command downloads a temporary copy and checks x264
without generating a key, opening a listener or changing existing settings.
