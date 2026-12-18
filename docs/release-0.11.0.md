This release lets a paired computer process **smart search, face detection and OCR** for Immich Expander 0.21.0 or later in Home Assistant. AI offloading starts disabled. Existing video encoding works without the new service.

| System | Installation |
| --- | --- |
| Windows 10 or 11 x64 | Run the x64 Setup executable or extract the Windows ZIP and follow its README. Open **AI offloading** to choose tasks and a shared limit. |
| Linux x86-64 or ARM64 with systemd | Extract the Linux ZIP. Run `python3 install.py --guide` and then `sudo python3 install.py`. Use `sudo immich-expander ai` to check AI settings. |
| macOS on Intel or Apple silicon | Extract the macOS ZIP. Run `python3 expander_macos.py setup` and then `python3 expander_macos.py serve`. Check settings with `python3 expander_macos.py ai` in another terminal. |

**Before enabling AI**, follow the [setup guide](https://github.com/Jirkas-prog/immich-expander-clients/blob/immich-expander-desktop-v0.11.0/README.md#optional-ai-offloading). Run the matching version of Immich Machine Learning locally on each participating computer. Publish its Docker port only on `127.0.0.1:13003:3003`. Linux and macOS require Python 3.10 or later and the optional `cryptography` package for AI.

**Privacy and limits** — Paired computers can receive image previews and search text. The AI channel uses authenticated encryption on the pairing port. Restrict access to Home Assistant. Allow the desired tasks on each computer, start with one concurrent AI request and assign the computer under **Offloading → AI tasks**. The original Immich service handles disabled tasks and requests that no computer can take. Face grouping stays in Immich.

**Updating** — Check the package against the attached `SHA256SUMS`. Let active jobs finish, keep your private settings and pairing data, then quit the Windows client and rerun Setup, rerun the Linux installer or replace the extracted macOS files and restart the worker. Verify the connection and a sample video. To roll back, restore the original machine learning URLs in **AI tasks**, stop new work and reinstall the previous verified package.
