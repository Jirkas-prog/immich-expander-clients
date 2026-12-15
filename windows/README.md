# Video Tunnel for Windows

Windows 10/11 x64 tray application for a notebook with an NVIDIA GPU and a current NVENC-capable driver. Download this repository from GitHub and run `install.ps1` from this directory using Windows PowerShell. The installer verifies the pinned upstream binary archive, builds the tray application with the Windows .NET Framework compiler and installs a per-user Start Menu shortcut.

Select the connected home network by name, enable encoding and copy the pairing credential into the Home Assistant app. The selection uses the Windows Network List Manager profile ID. The listener binds to a private IPv4 address. Re-pair if the notebook obtains a different address; a DHCP reservation avoids this. Windows Firewall must allow TCP 5050 from the Home Assistant host on the private network. The installer leaves firewall policy to the administrator.

Windows starts the app in the notification area at user sign-in. Encoding is enabled by default on the selected home network. Choose that network once while connected. Subsequent sign-ins retain your network and your latest encoding preference. Open Video Tunnel from Start or the tray to change them.

Closing the window leaves the tray running. Use the tray menu to reopen, disable encoding or exit. The shared secret is generated locally and stored using Windows DPAPI for the current user. For removal, exit the tray, delete the installed VideoTunnel program folder, both Video Tunnel shortcuts (Start Menu and Startup) and the per-user registry key `HKCU\Software\VideoTunnel`.
