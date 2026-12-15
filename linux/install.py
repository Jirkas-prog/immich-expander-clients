#!/usr/bin/env python3
"""Install the systemd companion and a checksum-verified ffmpeg-over-ip release."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import urllib.request
import zipfile

from expander import CONFIG, CODECS, lan, replace

SOURCE = Path(__file__).resolve().parent
ROOT = Path("/opt/immich-expander-linux")
HASHES = {
    "amd64": "ad089a06cc08c075b975ed07a42133ecab09c13f129e10e5b429b9e357904d65",
    "arm64": "1719beec0947328967b3c6a67fb5e7aeeb8f001d7c567bbe1102a0c65986d6f0",
}


def install():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--listen", required=True, type=lan, help="Local LAN IPv4")
    parser.add_argument("--assistant", required=True, type=lan, help="Home Assistant LAN IPv4")
    parser.add_argument("--port", type=int, default=5050)
    parser.add_argument("--codec", choices=CODECS, default="vaapi")
    parser.add_argument("--archive", type=Path, help="Use a previously downloaded official ZIP")
    args = parser.parse_args()
    if os.geteuid() != 0 or not 1024 <= args.port <= 65535:
        parser.error("Run as root, with a port from 1024 to 65535")
    arch = {"x86_64":"amd64", "aarch64":"arm64"}[platform.machine()]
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
            with zipfile.ZipFile(archive) as package:
                for name in ("ffmpeg", "ffprobe", "ffmpeg-over-ip-server", "LICENSE", "LICENSE.ffmpeg"):
                    with package.open(name) as src, (directory/name).open("wb") as out:
                        shutil.copyfileobj(src, out)
                    (directory/name).chmod(0o644 if name.startswith("LICENSE") else 0o755)
            directory.rename(release)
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
    subprocess.run(["install","-m","0755",SOURCE/"expander.py",cli], check=True)
    subprocess.run(["install","-m","0644",SOURCE/"immich-expander.service",unit], check=True)
    config = dict(listen=args.listen, assistant=args.assistant, port=args.port, codec=args.codec)
    if CONFIG.is_file():
        previous = json.loads(CONFIG.read_text())
        if "max_jobs" in previous:
            config["max_jobs"] = previous["max_jobs"]
    replace(CONFIG, json.dumps(config).encode())
    CONFIG.chmod(0o644)
    subprocess.run(["systemctl","daemon-reload"], check=True)
    subprocess.run(["systemctl","enable","immich-expander.service"], check=True)
    subprocess.run(["systemctl","restart","immich-expander.service"], check=True)


if __name__ == "__main__":
    install()
