#!/usr/bin/env python3
"""Install the systemd companion and a checksum-verified ffmpeg-over-ip release."""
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

from expander import (CONFIG, CODECS, RUN, Parser, add_language, first_run, friendly_error,
                      guide, lan, language, probe, replace, set_language, tr)

SOURCE = Path(__file__).resolve().parent
ROOT = Path("/opt/immich-expander-linux")
SYSTEMD = Path("/run/systemd/system")
UNIT = Path("/etc/systemd/system/immich-expander.service")
CLI = Path("/usr/local/bin/immich-expander")
HASHES = {
    "amd64": "ad089a06cc08c075b975ed07a42133ecab09c13f129e10e5b429b9e357904d65",
    "arm64": "1719beec0947328967b3c6a67fb5e7aeeb8f001d7c567bbe1102a0c65986d6f0",
}


def architecture(machine):
    names = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}
    if machine.lower() not in names:
        raise ValueError(tr(f"No official Linux server archive for {machine}. Use x86-64 or ARM64.",
                            f"Pro {machine} není dostupný oficiální balíček pro Linux. Použij x86-64 nebo ARM64."))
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
            raise ValueError(tr(f"Missing encoder device {path}", f"Chybí zařízení kodéru {path}"))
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
            detail = (tr("Check the video device group.", "Zkontroluj skupinu grafického zařízení.")
                      if isinstance(exc, KeyError) else friendly_error(exc))
            print(tr(f"{codec} unavailable. ", f"{codec} není dostupný. ") + detail, file=sys.stderr)
            continue
        return codec, access
    raise RuntimeError(tr(f"No working H.264 encoder for {requested}. Check systemd, drivers and FFmpeg.",
                          f"Kodér H.264 pro volbu {requested} není dostupný. Zkontroluj systemd, ovladače a FFmpeg."))


def arguments():
    argv = set_language(sys.argv[1:], CONFIG)
    parser = Parser(description=tr(__doc__, "Instalace služby systemd a ověřeného balíčku ffmpeg-over-ip."))
    add_language(parser)
    parser.add_argument("--guide", action="store_true", help=tr("Show setup and troubleshooting without installing",
                                                               "Zobrazit postup nastavení a řešení problémů bez instalace"))
    parser.add_argument("--listen", type=lan, help=tr("Local LAN IPv4, detected from the route by default",
                                                     "Místní adresa IPv4 počítače, standardně zjištěná podle trasy"))
    parser.add_argument("--assistant", type=lan, help=tr("Home Assistant LAN IPv4, required for unattended first install",
                                                        "Místní adresa IPv4 Home Assistantu, nutná při první instalaci bez průvodce"))
    parser.add_argument("--port", type=int, help=tr("Listening TCP port (default 5050)", "Naslouchací port TCP (výchozí 5050)"))
    parser.add_argument("--codec", choices=["auto", *CODECS], help=tr("Default on first install: auto", "Výchozí volba při první instalaci je auto"))
    parser.add_argument("--max-jobs", type=int, choices=range(1, 9), help=tr("Local limit for simultaneous videos",
                                                                           "Místní limit souběžných převodů"))
    parser.add_argument("--archive", type=Path, help=tr("Use a previously downloaded official ZIP", "Použít stažený oficiální archiv ZIP"))
    args = parser.parse_args(argv)
    if args.guide:
        guide()
        parser.exit()
    if sys.platform != "linux" or not SYSTEMD.is_dir():
        parser.error(tr("Use a Linux host running systemd.", "Instalace vyžaduje Linux se spuštěným systemd."))
    if os.geteuid() != 0:
        parser.error(tr("Run with sudo.", "Spusť instalátor pomocí sudo."))
    previous = json.loads(CONFIG.read_text(encoding="utf-8")) if CONFIG.is_file() else {}
    if not isinstance(previous, dict):
        parser.error(tr("Expected an object in the saved client settings.", "Uložené nastavení musí být objekt JSON."))
    args.previous = previous
    args.assistant = args.assistant or previous.get("assistant")
    if not args.assistant and not previous and not argv:
        args.assistant = first_run()
        if not args.assistant and sys.stdin.isatty() and sys.stdout.isatty():
            parser.exit(0, tr("Setup cancelled. No changes made.\n", "Instalace byla zrušena bez změn.\n"))
    if not args.assistant:
        parser.error(tr("Supply --assistant with the Home Assistant LAN IPv4 address.",
                        "Za --assistant zadej místní adresu IPv4 Home Assistantu."))
    args.assistant = lan(args.assistant)
    saved_listen = previous.get("listen") if args.assistant == previous.get("assistant") else None
    args.listen = lan(args.listen or saved_listen or local_address(args.assistant))
    if args.listen == args.assistant:
        parser.error(tr("The encoder and Home Assistant must have different LAN addresses.",
                        "Kodér a Home Assistant musí mít různé adresy v místní síti."))
    args.port = previous.get("port", 5050) if args.port is None else args.port
    if type(args.port) is not int or not 1024 <= args.port <= 65535:
        parser.error(tr("Choose a TCP port from 1024 to 65535.", "Vyber port TCP od 1024 do 65535."))
    args.codec = args.codec or previous.get("codec", "auto")
    args.max_jobs = args.max_jobs or previous.get("max_jobs", 8 if previous else 1)
    if args.codec not in ("auto", *CODECS) or type(args.max_jobs) is not int or not 1 <= args.max_jobs <= 8:
        parser.error(tr("Check the saved codec and maximum jobs.", "Zkontroluj uložený kodek a maximální počet převodů."))
    return args


def install():
    args = arguments()
    arch = architecture(platform.machine())
    if not shutil.which("systemd-run"):
        raise RuntimeError(tr("The installer requires systemd-run.", "Instalátor vyžaduje program systemd-run."))
    ROOT.mkdir(mode=0o755, exist_ok=True)
    release = ROOT / ("encoder-7.0.0-" + arch)
    if not release.is_dir():
        with tempfile.TemporaryDirectory(dir=ROOT) as temp:
            stage = Path(temp)
            archive = args.archive
            if not archive:
                print(tr("Downloading the encoder…", "Stahuji kodér…"), flush=True)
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
                    raise ValueError(tr("Encoder archive SHA-256 mismatch. Check the architecture and download the ZIP again.",
                                        "Kontrolní součet SHA-256 nesouhlasí. Zkontroluj architekturu a stáhni ZIP znovu."))
                directory = stage / "encoder"
                directory.mkdir(mode=0o755)
                with zipfile.ZipFile(stream) as package:
                    for name in ("ffmpeg", "ffprobe", "ffmpeg-over-ip-server", "LICENSE", "LICENSE.ffmpeg"):
                        with package.open(name) as src, (directory/name).open("xb") as out:
                            shutil.copyfileobj(src, out)
                        (directory/name).chmod(0o644 if name.startswith("LICENSE") else 0o755)
            directory.rename(release)
    print(tr("Testing H.264 encoding…", "Ověřuji kódování H.264…"), flush=True)
    codec, access = select_encoder(args.codec, release)
    status = RUN / "status.json"
    if status.exists():
        current = json.loads(status.read_text())
        if time.time() - current["timestamp"] < 10 and (
                current["streams"] or current["jobs"] or current.get("ai", {}).get("active")):
            raise RuntimeError(tr("Active transfers. Run sudo immich-expander pause and retry when idle.",
                                  "Probíhají přenosy. Spusť sudo immich-expander pause a po dokončení zkus instalaci znovu."))
    target = ROOT / "encoder"
    if not target.is_symlink() or target.resolve() != release:
        if target.exists() and not target.is_symlink():
            raise RuntimeError(tr("Unexpected directory at the encoder link. Check the installation.",
                                  "Na místě odkazu na kodér je adresář. Zkontroluj instalaci."))
        with tempfile.TemporaryDirectory(dir=ROOT) as temp:
            link = Path(temp)/"release"
            link.symlink_to(release)
            os.replace(link, target)
    CLI.parent.mkdir(parents=True, exist_ok=True)
    # Normalize line endings for the executable shebang even in a Windows checkout.
    replace(CLI, (SOURCE / "expander.py").read_text(encoding="utf-8").encode(), mode=0o755)
    template = (SOURCE / "immich-expander.service").read_text(encoding="utf-8")
    unit_text = template.replace("DevicePolicy=closed", "\n".join(["DevicePolicy=closed", *access]))
    replace(UNIT, unit_text.encode(), mode=0o644)
    config = dict(args.previous, listen=args.listen, assistant=args.assistant, port=args.port,
                  codec=codec, max_jobs=args.max_jobs, language=language())
    replace(CONFIG, json.dumps(config).encode(), mode=0o644)
    print(tr("Starting the service. This may take 30 seconds…", "Spouštím službu. Může to trvat 30 sekund…"), flush=True)
    subprocess.run(["systemctl","daemon-reload"], check=True, stderr=subprocess.PIPE)
    subprocess.run(["systemctl","enable","immich-expander.service"], check=True, stderr=subprocess.PIPE)
    started = time.time()
    subprocess.run(["systemctl","restart","immich-expander.service"], check=True, stderr=subprocess.PIPE)
    for _ in range(120):
        try:
            current = json.loads(status.read_text())
        except FileNotFoundError:
            current = {}
        if current.get("timestamp", 0) >= started and current.get("codec") == codec:
            print(tr(f"Encoder ready on {args.listen}:{args.port} ({codec}, {arch}).",
                     f"Kodér je připraven na adrese {args.listen}:{args.port} ({codec}, {arch})."))
            print(tr("Run sudo immich-expander pair privately.\nOpen Offloading > Devices and pairing > Pair computer.",
                     "V soukromém okně spusť sudo immich-expander pair.\nOtevři Offloading > Zařízení a párování > Spárovat počítač."))
            print(tr("Run Test video, then save Encoding rules.\nFor troubleshooting, run immich-expander help.",
                     "Otestuj převod videa a ulož pravidla kódování.\nŘešení problémů najdeš pod příkazem immich-expander help."))
            return
        time.sleep(0.25)
    raise RuntimeError(tr("The service did not report readiness. Check journalctl -u immich-expander.",
                          "Služba nepotvrdila spuštění. Zkontroluj journalctl -u immich-expander."))


if __name__ == "__main__":
    try:
        install()
    except zipfile.BadZipFile:
        sys.exit(tr("Invalid encoder ZIP. Download it again.", "Neplatný archiv kodéru. Stáhni ZIP znovu."))
    except (KeyError, TypeError, AttributeError):
        sys.exit(tr("Invalid service status or package contents.", "Neplatný stav služby nebo obsah balíčku."))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(friendly_error(exc))
