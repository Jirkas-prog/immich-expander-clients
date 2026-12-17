#!/usr/bin/env python3
"""Foreground Immich Expander companion for macOS. Run setup, pair, then serve."""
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
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE if (HERE / "expander.py").is_file() else HERE.parent / "linux"))
import expander
from expander import VERSION, tr

SHA256 = {
    "amd64": "e7123c89a03ad14890e9f9be6b57bb147799c5c66ed42da56dc68a9234952200",
    "arm64": "557a6925f36067c7f014c3fcbfe01576edfa454fade6dcdf85f514aa073c2bc6",
}
FILES = ("ffmpeg", "ffprobe", "ffmpeg-over-ip-server", "LICENSE", "LICENSE.ffmpeg")


def paths(home, machine):
    arch = {"x86_64": "amd64", "arm64": "arm64"}.get(machine)
    if not arch:
        raise ValueError(tr(f"Unsupported Mac architecture ({machine}). Use Intel or Apple Silicon Python.",
                            f"Nepodporovaná architektura Macu ({machine}). Použij Python pro Intel nebo Apple Silicon."))
    root = home / ".immich-expander"
    if len(os.fsencode(root / "encoder.sock")) >= 104:
        raise ValueError(tr("Your home path is too long for the local encoder socket.",
                            "Cesta k domovské složce je příliš dlouhá pro místní spojení s kodérem."))
    expander.STATE = expander.RUN = root
    expander.CONFIG = root / "config.json"
    expander.BIN = root / f"encoder-7.0.0-{arch}"
    return arch


def install_encoder(arch, archive):
    if expander.BIN.exists():
        expander.probe("x264")
        return
    with tempfile.TemporaryDirectory(dir=expander.STATE) as tmp:
        stage = Path(tmp) / "encoder"
        stage.mkdir(mode=0o700)
        name = f"macos-{arch}-ffmpeg-over-ip-server.zip"
        if archive is None:
            archive = Path(tmp) / "server.zip"
            url = f"https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/{name}"
            print(tr("Downloading the encoder…", "Stahuji kodér…"), flush=True)
            try:
                with urllib.request.urlopen(url, timeout=60) as response, archive.open("wb") as out:
                    shutil.copyfileobj(response, out)
            except OSError as exc:
                raise RuntimeError(tr(f"Download failed. Check your connection or use --archive {name}.",
                                      f"Stažení se nezdařilo. Zkontroluj připojení nebo použij --archive {name}.")) from exc
        try:
            stream = archive.open("rb")
        except OSError as exc:
            raise RuntimeError(tr(f"Cannot open the ZIP. Check the path and read access to {name}.",
                                  f"ZIP nelze otevřít. Zkontroluj cestu a oprávnění ke čtení souboru {name}.")) from exc
        with stream:
            digest = hashlib.sha256()
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
            if digest.hexdigest() != SHA256[arch]:
                raise ValueError(tr(f"SHA-256 mismatch. Download the official {name} for this Mac. Nothing was installed.",
                                    f"Kontrolní součet SHA-256 nesouhlasí. Stáhni oficiální {name} pro tento Mac. Nic se nenainstalovalo."))
            try:
                with zipfile.ZipFile(stream) as package:
                    for member in FILES:
                        path = stage / member
                        with package.open(member) as src, path.open("xb") as dst:
                            shutil.copyfileobj(src, dst)
                        path.chmod(0o600 if member.startswith("LICENSE") else 0o700)
            except (zipfile.BadZipFile, KeyError, RuntimeError, EOFError) as exc:
                raise ValueError(tr(f"Invalid or incomplete ZIP. Download {name} again.",
                                    f"Neplatný nebo neúplný ZIP. Stáhni {name} znovu.")) from exc
        print(tr("Testing H.264 encoding…", "Ověřuji kódování H.264…"), flush=True)
        expander.probe("x264", directory=stage)
        stage.rename(expander.BIN)


def local_address(assistant):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.connect((assistant, 8123))
        return expander.lan(sock.getsockname()[0])


def setup(arch, argv, *, language_selected=False):
    if not language_selected:
        argv = expander.set_language(argv, expander.CONFIG)
    parser = expander.Parser(prog="expander_macos.py setup", description=f"Immich Expander {VERSION} · macOS",
                             usage=tr("%(prog)s [options]", "%(prog)s [volby]"))
    expander.add_language(parser)
    parser.add_argument("--assistant", type=expander.lan, metavar="HA_IP",
                        help=tr("Home Assistant LAN IPv4", "Místní adresa IPv4 Home Assistantu"))
    parser.add_argument("--listen", type=expander.lan, metavar="MAC_IP", help=tr(
        "This Mac's LAN IPv4 (defaults to the route to Home Assistant)",
        "Místní adresa IPv4 tohoto Macu (automaticky podle spojení s Home Assistantem)"))
    parser.add_argument("--port", type=int, help=tr("TCP port (initially 5050)", "Port TCP (výchozí 5050)"))
    parser.add_argument("--max-jobs", type=int, choices=range(1, 9), metavar="1–8", help=tr(
        "Local job limit (initially 1)", "Nejvyšší počet souběžných převodů na Macu (výchozí 1)"))
    parser.add_argument("--archive", type=Path, metavar="ZIP", help=tr(
        "Official macOS v7.0.0 server ZIP for offline setup", "Oficiální ZIP serveru v7.0.0 pro macOS k instalaci bez internetu"))
    args = parser.parse_args(argv)
    previous = expander.settings() if expander.CONFIG.exists() else {}
    if not previous and not argv:
        args.assistant = expander.first_run(mac=True)
        if not args.assistant and sys.stdin.isatty() and sys.stdout.isatty():
            print(tr("Setup cancelled. No encoder or configuration installed.",
                     "Instalace zrušena. Kodér se nenainstaloval a nastavení se neuložilo."))
            return
    args.assistant = args.assistant or previous.get("assistant")
    if not args.assistant:
        parser.error(tr("Supply --assistant with the Home Assistant LAN IPv4 address.",
                        "Za --assistant zadej místní adresu IPv4 Home Assistantu."))
    if args.port is None:
        args.port = previous.get("port", 5050)
    args.max_jobs = args.max_jobs or previous.get("max_jobs", 1)
    if not args.listen and args.assistant == previous.get("assistant"):
        args.listen = previous.get("listen")
    if not args.listen:
        args.listen = local_address(args.assistant)
    if not 1024 <= args.port <= 65535 or args.listen == args.assistant:
        parser.error(tr("Choose two different LAN addresses and a port from 1024 to 65535.",
                        "Zvol dvě různé místní adresy a port od 1024 do 65535."))
    install_encoder(arch, args.archive)
    expander.key()
    cfg = dict(previous, assistant=args.assistant, listen=args.listen, port=args.port,
               max_jobs=args.max_jobs, codec="x264", language=expander.language())
    expander.replace(expander.CONFIG, json.dumps(cfg).encode())
    print(tr(f"H.264 CPU encoder ready on {args.listen}:{args.port}.",
             f"Procesorový kodér H.264 je připraven na adrese {args.listen}:{args.port}."))
    print(tr("Start the encoder in this Terminal.", "V tomto okně Terminálu spusť kodér."))
    print("  python3 expander_macos.py serve")
    print(tr("Get the private pairing code in a second Terminal.", "Ve druhém okně Terminálu si zobraz soukromý párovací kód."))
    print("  python3 expander_macos.py pair")
    print(tr("Open Offloading > Devices and pairing > Pair computer. Test a video and save Encoding rules.",
             "Otevři Offloading > Zařízení a párování > Spárovat počítač. Vyzkoušej převod a ulož pravidla kódování."))


def check_private(root):
    if root.is_symlink() or root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o077:
        raise RuntimeError(tr("Use a private ~/.immich-expander directory owned by you (mode 700).",
                              "Složku ~/.immich-expander musíš vlastnit a mít k ní přístup jen ty (režim 700)."))


def main():
    root = Path.home() / ".immich-expander"
    config = root / "config.json"
    argv = expander.set_language(sys.argv[1:], config)
    command = argv[0] if argv else None
    fresh = not config.exists()
    if command in ("-h", "--help", "guide", "help") or (not command and (
            not fresh or not sys.stdin.isatty() or not sys.stdout.isatty() or platform.system() != "Darwin")):
        if not fresh and argv != sys.argv[1:] and platform.system() == "Darwin" and os.geteuid() != 0:
            check_private(root)
            expander.save_language(config)
        expander.guide(mac=True)
        print("setup --assistant HA_IP [--listen MAC_IP] [--port 5050]")
        print("      [--max-jobs 1] [--archive ZIP] [--lang {cs,en}]")
        print(tr("smoke-test checks the encoder in a temporary directory.",
                 "Příkaz smoke-test ověří kodér v dočasné složce."))
        return
    if command == "setup" and any(arg in ("-h", "--help") for arg in argv[1:]):
        return setup(None, argv[1:], language_selected=True)
    if platform.system() != "Darwin" or os.geteuid() == 0:
        raise RuntimeError(tr("Run as a regular macOS user without sudo.",
                              "Spusť příkaz v macOS jako běžný uživatel bez sudo."))
    import fcntl
    os.umask(0o077)
    if argv == ["smoke-test"]:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            arch = paths(Path(tmp), platform.machine())
            expander.STATE.mkdir(mode=0o700)
            install_encoder(arch, None)
            print(tr(f"macOS {arch} verified. Five synthetic frames encoded with libx264.",
                     f"macOS {arch} ověřen. Kodér libx264 zpracoval pět testovacích snímků."))
        return
    arch = paths(Path.home(), platform.machine())
    root.mkdir(mode=0o700, exist_ok=True)
    check_private(root)
    if command in (None, "setup", "serve"):
        with (root / "worker.lock").open("a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise RuntimeError(tr("An encoder or setup is already running. Stop it with Ctrl+C first.",
                                      "Kodér nebo instalace už běží. Nejdřív je ukonči pomocí Ctrl+C.")) from None
            if command in (None, "setup"):
                return setup(arch, argv[1:], language_selected=True)
            if expander.CONFIG.exists():
                print(tr("Starting the encoder. Keep this window open. Press Ctrl+C to stop.",
                         "Spouštím kodér. Nech okno otevřené. Kodér zastavíš pomocí Ctrl+C."), flush=True)
                return expander.main(mac=True)
    if not expander.CONFIG.exists():
        raise RuntimeError(tr("Run 'python3 expander_macos.py setup --help' first.",
                              "Nejdřív spusť 'python3 expander_macos.py setup --help'."))
    expander.main(mac=True)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (KeyError, TypeError):
        sys.exit(tr("Invalid client settings or status. Run python3 expander_macos.py help.",
                    "Neplatné nastavení nebo stav klienta. Spusť python3 expander_macos.py help."))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(expander.friendly_error(exc))
