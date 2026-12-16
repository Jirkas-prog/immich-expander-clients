#!/usr/bin/env python3
"""Install the systemd companion and a checksum-verified ffmpeg-over-ip release."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile

from expander import CONFIG, CODECS, RUN, first_run, guide, lan, probe, replace

SOURCE = Path(__file__).resolve().parent
ROOT = Path("/opt/immich-expander-linux")
HASHES = {
    "amd64": "ad089a06cc08c075b975ed07a42133ecab09c13f129e10e5b429b9e357904d65",
    "arm64": "1719beec0947328967b3c6a67fb5e7aeeb8f001d7c567bbe1102a0c65986d6f0",
}


def architecture(machine):
    names = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}
    if machine.lower() not in names:
        raise ValueError(f"No official Linux server archive for {machine}. Use x86-64 or ARM64.")
    return names[machine.lower()]


def local_address(assistant):
    # Query the kernel's route without sending a datagram.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.connect((assistant, 8123))
        return lan(sock.getsockname()[0])


def device_access(codec):
    if codec == "x264":
        return []
    import grp

    if codec == "vaapi":
        devices = [Path("/dev/dri/renderD128")]
    else:
        devices = [Path("/dev/nvidiactl"), Path("/dev/nvidia0")]
        devices.extend(p for p in (Path("/dev/nvidia-uvm"), Path("/dev/nvidia-modeset")) if p.exists())
    access = []
    groups = set()
    for path in devices:
        if not path.is_char_device():
            raise ValueError(f"Missing encoder device {path}")
        gid = path.stat().st_gid
        if gid and grp.getgrgid(gid).gr_name in ("render", "video"):
            groups.add(grp.getgrgid(gid).gr_name)
        access.append(f"DeviceAllow={path} rw")
    if groups:
        access.append("SupplementaryGroups=" + " ".join(sorted(groups)))
    return access


def select_encoder(requested, directory):
    candidates = ("nvenc", "vaapi", "x264") if requested == "auto" else (requested,)
    for codec in candidates:
        try:
            access = device_access(codec)
            # Run the test as an isolated service user, with the same device access as the client.
            command = ["systemd-run", "--quiet", "--wait", "--pipe", "--collect",
                       "--property=DynamicUser=yes", "--property=DevicePolicy=closed",
                       "--property=RuntimeMaxSec=17s", "--"]
            command[-1:-1] = ["--property=" + value for value in access]
            probe(codec, directory=directory, prefix=command)
        except (ValueError, KeyError, subprocess.SubprocessError) as exc:
            print(f"{codec} unavailable: {exc}", file=sys.stderr)
            continue
        return codec, access
    raise RuntimeError(f"No working H.264 encoder for {requested}. Check systemd, drivers and FFmpeg.")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--guide", action="store_true", help="Show setup and troubleshooting without installing")
    parser.add_argument("--listen", type=lan, help="Local LAN IPv4, detected from the route by default")
    parser.add_argument("--assistant", type=lan, help="Home Assistant LAN IPv4, required for unattended first install")
    parser.add_argument("--port", type=int, help="Listening TCP port (default 5050)")
    parser.add_argument("--codec", choices=["auto", *CODECS], help="Default on first install: auto")
    parser.add_argument("--max-jobs", type=int, choices=range(1, 9), help="Local limit for simultaneous videos")
    parser.add_argument("--archive", type=Path, help="Use a previously downloaded official ZIP")
    args = parser.parse_args()
    if args.guide:
        guide()
        parser.exit()
    if sys.platform != "linux" or not Path("/run/systemd/system").is_dir():
        parser.error("Use a Linux host running systemd.")
    if os.geteuid() != 0:
        parser.error("Run with sudo.")
    previous = json.loads(CONFIG.read_text()) if CONFIG.is_file() else {}
    if not isinstance(previous, dict):
        parser.error("Expected an object in the saved client settings.")
    args.assistant = args.assistant or previous.get("assistant")
    if not args.assistant and not previous and len(sys.argv)==1:
        args.assistant = first_run()
        if not args.assistant and sys.stdin.isatty() and sys.stdout.isatty():
            parser.exit(0, "Setup cancelled. No changes made.\n")
    if not args.assistant:
        parser.error("Supply --assistant with the Home Assistant LAN IPv4 address.")
    args.assistant = lan(args.assistant)
    saved_listen = previous.get("listen") if args.assistant == previous.get("assistant") else None
    args.listen = lan(args.listen or saved_listen or local_address(args.assistant))
    if args.listen == args.assistant:
        parser.error("The encoder and Home Assistant must have different LAN addresses.")
    args.port = previous.get("port", 5050) if args.port is None else args.port
    if type(args.port) is not int or not 1024 <= args.port <= 65535:
        parser.error("Choose a TCP port from 1024 to 65535.")
    args.codec = args.codec or previous.get("codec", "auto")
    args.max_jobs = args.max_jobs or previous.get("max_jobs", 8 if previous else 1)
    if args.codec not in ("auto", *CODECS) or type(args.max_jobs) is not int or not 1 <= args.max_jobs <= 8:
        parser.error("Check the saved codec and maximum jobs.")
    return args


def install():
    args = arguments()
    arch = architecture(platform.machine())
    if not shutil.which("systemd-run"):
        raise RuntimeError("The installer requires systemd-run.")
    ROOT.mkdir(mode=0o755, exist_ok=True)
    release = ROOT / ("encoder-7.0.0-" + arch)
    if not release.is_dir():
        with tempfile.TemporaryDirectory(dir=ROOT) as temp:
            stage = Path(temp)
            archive = args.archive
            if not archive:
                archive = stage / "download.zip"
                url = ("https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/"
                       f"linux-{arch}-ffmpeg-over-ip-server.zip")
                with urllib.request.urlopen(url, timeout=90) as src, archive.open("wb") as out:
                    shutil.copyfileobj(src, out)
            digest = hashlib.sha256()
            with archive.open("rb") as stream:
                for block in iter(lambda: stream.read(1024*1024), b""):
                    digest.update(block)
                if digest.hexdigest() != HASHES[arch]:
                    raise ValueError("Encoder archive checksum mismatch")
                directory = stage / "encoder"
                directory.mkdir(mode=0o755)
                with zipfile.ZipFile(stream) as package:
                    for name in ("ffmpeg", "ffprobe", "ffmpeg-over-ip-server", "LICENSE", "LICENSE.ffmpeg"):
                        with package.open(name) as src, (directory/name).open("xb") as out:
                            shutil.copyfileobj(src, out)
                        (directory/name).chmod(0o644 if name.startswith("LICENSE") else 0o755)
            directory.rename(release)
    codec, access = select_encoder(args.codec, release)
    status = RUN / "status.json"
    if status.exists():
        current = json.loads(status.read_text())
        if time.time() - current["timestamp"] < 10 and (current["streams"] or current["jobs"]):
            raise RuntimeError("Active transfers. Run sudo immich-expander pause and retry when idle.")
    target = ROOT / "encoder"
    if not target.is_symlink() or target.resolve() != release:
        if target.exists() and not target.is_symlink():
            raise RuntimeError(f"Unexpected directory at {target}")
        with tempfile.TemporaryDirectory(dir=ROOT) as temp:
            link = Path(temp)/"release"
            link.symlink_to(release)
            os.replace(link, target)
    unit = Path("/etc/systemd/system/immich-expander.service")
    cli = Path("/usr/local/bin/immich-expander")
    cli.parent.mkdir(parents=True, exist_ok=True)
    replace(cli, (SOURCE/"expander.py").read_text().encode())
    cli.chmod(0o755)
    template = (SOURCE / "immich-expander.service").read_text()
    unit_text = template.replace("DevicePolicy=closed", "\n".join(["DevicePolicy=closed", *access]))
    replace(unit, unit_text.encode())
    unit.chmod(0o644)
    config = dict(listen=args.listen, assistant=args.assistant, port=args.port, codec=codec, max_jobs=args.max_jobs)
    replace(CONFIG, json.dumps(config).encode())
    CONFIG.chmod(0o644)
    subprocess.run(["systemctl","daemon-reload"], check=True)
    subprocess.run(["systemctl","enable","immich-expander.service"], check=True)
    started = time.time()
    subprocess.run(["systemctl","restart","immich-expander.service"], check=True)
    for _ in range(120):
        try:
            current = json.loads(status.read_text())
        except FileNotFoundError:
            current = {}
        if current.get("timestamp", 0) >= started and current.get("codec") == codec:
            print(f"Encoder ready on {args.listen}:{args.port} ({codec}, {arch}).")
            print("Run sudo immich-expander pair privately. In Immich Expander, open Offloading > Devices and pairing > Pair computer.")
            print("Run Test video, then save Encoding rules. For troubleshooting, run immich-expander help.")
            return
        time.sleep(0.25)
    raise RuntimeError("The service did not report readiness. Check journalctl -u immich-expander.")


if __name__ == "__main__":
    try:
        install()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        sys.exit(str(exc))
