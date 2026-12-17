Use your computer to encode videos for the **Immich Expander** app in Home Assistant. This release adds Czech and English setup, help and diagnostics to both terminal clients. Windows gives more specific guidance when saving preferences or changing sign-in startup fails.

| System | Installation |
| --- | --- |
| Windows 10 or 11 x64 | Run the x64 Setup executable or extract the Windows ZIP and follow its README. Choose English or Czech in Settings → General. |
| Linux x86-64 or ARM64 with systemd | Extract the Linux ZIP. Run `python3 install.py --guide --lang en` for help or `sudo python3 install.py --lang cs` for Czech setup. |
| macOS on Intel or Apple silicon | Extract the macOS ZIP. Run `python3 expander_macos.py setup --lang en` and then `python3 expander_macos.py serve`. Leave the serving terminal open. |

Use Python 3.10 or later on Linux and macOS. Replace `en` with `cs` for Czech. The macOS client uses CPU encoding. Windows and Linux can use a supported GPU. Only allow the Home Assistant host to reach the encoder on a trusted network.

**Updating** — Let current jobs finish. Quit the old Windows client before running Setup. On Linux, rerun the installer. On macOS, stop serving, replace the extracted files together and start serving again. Keep existing preferences and pairing data. Command names and `--json` output are unchanged.

**Verification** — Compare the download's SHA-256 with the attached `SHA256SUMS`. Check the connection and run a test video from the Home Assistant app before assigning work.
