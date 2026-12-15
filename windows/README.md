# Video Tunnel for Windows

Windows 10/11 x64 tray application for a notebook with an NVIDIA GPU and a current NVENC-capable driver. Download this repository from GitHub and run `install.ps1` from this directory using Windows PowerShell. The installer verifies the pinned upstream binary archive, builds the tray application with the Windows .NET Framework compiler and installs a per-user Start Menu shortcut.

For a stable pairing, enter the Raspberry's Tailscale IPv4 and select the trusted home network or enter the home router's MAC address. Save and copy the pairing credential to the Home Assistant app. The notebook only accepts connections from that Raspberry on its Tailscale address, with the encoder bound to loopback. Home-only mode still requires a matching physical gateway or Windows network profile. A five-minute test allows that one peer while away and expires automatically. Both devices need Tailscale running for this mode.

For plain LAN use, leave the Tailscale peer field empty, select the connected private network and reserve the notebook's IPv4 address in DHCP. Windows Firewall must permit TCP 5050 from the Home Assistant host on the chosen interface.

Windows starts the app in the notification area at user sign-in. Encoding is enabled by default on the selected home network. Choose that network once while connected. Subsequent sign-ins retain your network and your latest encoding preference. Open Video Tunnel from Start or the tray to change them.

Closing the window leaves the tray running. Use the tray menu to reopen, disable encoding or exit. The shared secret is generated locally and stored using Windows DPAPI for the current user. For removal, exit the tray, delete the installed VideoTunnel program folder, both Video Tunnel shortcuts (Start Menu and Startup) and the per-user registry key `HKCU\Software\VideoTunnel`.
