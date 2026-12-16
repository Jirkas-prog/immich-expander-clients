#!/usr/bin/env python3
"""Foreground Immich Expander companion for macOS. Run setup, pair, then serve."""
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
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE if (HERE / "expander.py").is_file() else HERE.parent / "linux"))
import expander

SHA256 = {
    "amd64": "e7123c89a03ad14890e9f9be6b57bb147799c5c66ed42da56dc68a9234952200",
    "arm64": "557a6925f36067c7f014c3fcbfe01576edfa454fade6dcdf85f514aa073c2bc6",
}
FILES = ("ffmpeg", "ffprobe", "ffmpeg-over-ip-server", "LICENSE", "LICENSE.ffmpeg")


def paths(home, machine):
    arch = {"x86_64": "amd64", "arm64": "arm64"}.get(machine)
    if not arch:
        raise ValueError(f"Unsupported Mac architecture: {machine}")
    root = home / ".immich-expander"
    if len(os.fsencode(root / "encoder.sock")) >= 104:
        raise ValueError("Your home path is too long for the local encoder socket")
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
        if archive is None:
            archive = Path(tmp) / "server.zip"
            url = ("https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/"
                   f"macos-{arch}-ffmpeg-over-ip-server.zip")
            with urllib.request.urlopen(url, timeout=60) as response, archive.open("wb") as out:
                shutil.copyfileobj(response, out)
        with archive.open("rb") as stream:
            digest = hashlib.sha256()
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
            if digest.hexdigest() != SHA256[arch]:
                raise ValueError("Wrong archive or SHA-256 mismatch. No encoder installed.")
            with zipfile.ZipFile(stream) as package:
                for name in FILES:
                    path = stage / name
                    with package.open(name) as src, path.open("xb") as dst:
                        shutil.copyfileobj(src, dst)
                    path.chmod(0o600 if name.startswith("LICENSE") else 0o700)
        expander.probe("x264", directory=stage)
        stage.rename(expander.BIN)


def local_address(assistant):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.connect((assistant, 8123))
        return expander.lan(sock.getsockname()[0])


def setup(arch, argv):
    parser = argparse.ArgumentParser(prog="expander_macos.py setup")
    parser.add_argument("--assistant", type=expander.lan, help="Home Assistant LAN IPv4")
    parser.add_argument("--listen", type=expander.lan, help="This Mac's LAN IPv4 (default: route to Home Assistant)")
    parser.add_argument("--port", type=int, help="TCP port (initially 5050)")
    parser.add_argument("--max-jobs", type=int, choices=range(1, 9), help="Local job limit (initially 1)")
    parser.add_argument("--archive", type=Path, help="Official macOS v7.0.0 server ZIP for offline setup")
    args = parser.parse_args(argv)
    previous = expander.settings() if expander.CONFIG.exists() else {}
    if not previous and not argv:
        args.assistant = expander.first_run(mac=True)
        if not args.assistant and sys.stdin.isatty() and sys.stdout.isatty():
            print("Setup cancelled. No encoder or configuration installed.")
            return
    args.assistant = args.assistant or previous.get("assistant")
    if not args.assistant:
        parser.error("Supply --assistant with the Home Assistant LAN IPv4 address.")
    if args.port is None:
        args.port = previous.get("port", 5050)
    args.max_jobs = args.max_jobs or previous.get("max_jobs", 1)
    if not args.listen and args.assistant == previous.get("assistant"):
        args.listen = previous.get("listen")
    if not args.listen:
        args.listen = local_address(args.assistant)
    if not 1024 <= args.port <= 65535 or args.listen == args.assistant:
        parser.error("Choose two different LAN addresses and a port from 1024 to 65535")
    install_encoder(arch, args.archive)
    expander.key()
    cfg = dict(assistant=args.assistant, listen=args.listen, port=args.port,
               max_jobs=args.max_jobs, codec="x264")
    expander.replace(expander.CONFIG, json.dumps(cfg).encode())
    print(f"H.264 CPU encoder ready on {args.listen}:{args.port}.")
    print("Run python3 expander_macos.py serve. In a second Terminal run python3 expander_macos.py pair privately.")
    print("Open Offloading > Devices and pairing > Pair computer, test a video, then save Encoding rules.")


def main():
    command = sys.argv[1] if len(sys.argv) > 1 else None
    fresh = not (Path.home() / ".immich-expander" / "config.json").exists()
    if command in ("-h", "--help", "guide", "help") or (not command and (
            not fresh or not sys.stdin.isatty() or not sys.stdout.isatty() or platform.system() != "Darwin")):
        expander.guide(mac=True)
        print("setup --assistant HA_IP [--listen MAC_IP] [--port 5050] [--max-jobs 1] [--archive ZIP]")
        print("smoke-test checks the encoder in a temporary directory.")
        return
    if command == "setup" and any(arg in ("-h", "--help") for arg in sys.argv[2:]):
        return setup(None, sys.argv[2:])
    if platform.system() != "Darwin" or os.geteuid() == 0:
        raise RuntimeError("Run as a regular macOS user without sudo.")
    import fcntl
    os.umask(0o077)
    if sys.argv[1:] == ["smoke-test"]:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            arch = paths(Path(tmp), platform.machine())
            expander.STATE.mkdir(mode=0o700)
            install_encoder(arch, None)
            print(f"macOS {arch} verified. Five synthetic frames encoded with libx264.")
        return
    arch = paths(Path.home(), platform.machine())
    root = expander.STATE
    root.mkdir(mode=0o700, exist_ok=True)
    if root.is_symlink() or root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o077:
        raise RuntimeError(f"Expected a private directory owned by you (mode 700): {root}")
    if command in (None, "setup", "serve"):
        with (root / "worker.lock").open("a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise RuntimeError("An encoder or setup is already running. Stop it with Ctrl+C first.") from None
            if command in (None, "setup"):
                return setup(arch, sys.argv[2:])
            if expander.CONFIG.exists():
                print("Starting the encoder. Keep this window open. Press Ctrl+C to stop.")
                return expander.main(mac=True)
    if not expander.CONFIG.exists():
        raise RuntimeError("Run 'python3 expander_macos.py setup --help' first.")
    expander.main(mac=True)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (KeyError, TypeError):
        sys.exit("Invalid client settings or status. Run python3 expander_macos.py help.")
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        sys.exit(str(exc))
