#!/usr/bin/env python3
"""Immich Expander terminal companion for Linux and macOS."""
import argparse
import asyncio
import base64
import hmac
import ipaddress
import json
import os
from pathlib import Path
import secrets
import stat
import struct
import subprocess
import sys
import tempfile
import time

CONFIG = Path("/etc/immich-expander.json")
STATE = Path("/var/lib/immich-expander")
RUN = Path("/run/immich-expander")
BIN = Path("/opt/immich-expander-linux/encoder")
LAN = tuple(map(ipaddress.ip_network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")))
CODECS = {"vaapi": "h264_vaapi", "nvenc": "h264_nvenc", "x264": "libx264"}


def guide(mac=False):
    """Offline help must work without privileges, a running worker or a saved key."""
    cli = "python3 expander_macos.py" if mac else "sudo immich-expander"
    setup = cli + " setup" if mac else "sudo python3 install.py"
    start = (f"Run {cli} serve and keep that Terminal open. Use another Terminal for commands."
             if mac else "The systemd worker starts automatically. Check sudo systemctl status immich-expander.")
    print(f"""Immich Expander | {"macOS" if mac else "Linux"} setup and help

1. Use a trusted private LAN. Find the Home Assistant server's LAN IPv4.
   In the extracted folder run {setup} --assistant HA_IP
   Replace HA_IP with that address, without http, a hostname or a port.
   Use --listen PC_IP to select this computer's interface, --port for TCP
   (default 5050) and --max-jobs 1 to start with a single video.
2. {start}
3. Run {cli} pair privately. The code is a reusable secret.
   Paste it in Immich Expander > Offloading > Devices and pairing > Pair computer.
   Select this computer > Connection and pairing > Test video.
4. In Offloading > Encoding rules, add this computer, choose a mode that
   includes computers and save the rules. Check progress with {cli} status.

Troubleshooting
  No connection    Check the addresses and TCP port. Permit only Home Assistant
                   in the LAN firewall. Never forward the port to the internet.
                   If the PC address, port or codec changed, update the pairing.
  No new videos    Check both pauses, priority, available slots and the Immich
                   queue. A lower local job limit wins. The PC needs compatible H.264.
  Encoder failure  Run {cli} check to test five frames locally.
  Before updating  Pause new jobs and wait until jobs and transfers are both zero.

Commands: help | guide | status [--json] | check | pair | pause | resume | skip --id ID
Use {cli} resume to clear the local pause. Clear a remote pause in the add-on.
Skip affects one active conversion. Keep pairing codes and private paths out of logs.""")


def first_run(mac=False):
    """Never start an installation from redirected input or a default answer."""
    guide(mac)
    if not (sys.stdin.isatty() and sys.stdout.isatty()):
        return None
    try:
        while True:
            answer = input("\nHome Assistant LAN IPv4 (Enter to cancel): ").strip()
            if not answer:
                return None
            try:
                address = lan(answer)
                break
            except ValueError:
                print("Type the private IPv4 address only, for example 10.0.0.10.")
        effect = "save the configuration" if mac else "enable and start the systemd worker"
        print(f"Allow Home Assistant at {address} on TCP 5050. Limit this computer to one video.")
        if input(f"Install the verified encoder and {effect}? [y/N] ").strip().lower() in ("y", "yes"):
            return address
    except (EOFError, KeyboardInterrupt):
        print()
    return None


def lan(value):
    if not isinstance(value, str):
        raise ValueError("Choose a private LAN IPv4 address")
    ip = ipaddress.IPv4Address(value)
    if not any(ip in net for net in LAN):
        raise ValueError("Choose a private LAN IPv4 address")
    return str(ip)


def replace(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as out:
        try:
            out.write(data)
            out.flush()
            os.fsync(out.fileno())
        except BaseException:
            os.unlink(out.name)
            raise
    try:
        os.replace(out.name, path)
    finally:
        Path(out.name).unlink(missing_ok=True)


def settings():
    try:
        cfg = json.loads(CONFIG.read_text())
    except FileNotFoundError:
        raise RuntimeError("Client not configured. Run the help command for setup steps.") from None
    if not isinstance(cfg, dict) or not isinstance(cfg.get("codec"), str) or cfg["codec"] not in CODECS:
        raise ValueError("Invalid codec in the saved settings. Run help for setup steps.")
    if lan(cfg.get("listen")) == lan(cfg.get("assistant")):
        raise ValueError("The encoder and Home Assistant must have different LAN addresses.")
    if type(cfg.get("port")) is not int or not 1024 <= cfg["port"] <= 65535:
        raise ValueError("Choose a TCP port from 1024 to 65535.")
    if type(cfg.get("max_jobs",8)) is not int or not 1 <= cfg.get("max_jobs",8) <= 8:
        raise ValueError("max_jobs must be an integer from 1 to 8")
    return cfg


def key(*, create=True):
    path = STATE / "pairing.key"
    if create and not path.exists():
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            pass
        else:
            with os.fdopen(fd, "wb") as stream:
                stream.write(base64.b64encode(secrets.token_bytes(32)))
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        raise RuntimeError("Pairing key missing. Check setup and start the encoder before pairing.") from None
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_mode & 0o077:
            raise RuntimeError("Expected a private pairing.key file (mode 600). Check the file permissions.")
        secret = stream.read(45)
    if len(secret) != 44 or len(base64.b64decode(secret, validate=True)) != 32:
        raise ValueError("Invalid pairing key")
    return secret


def probe(codec, *, directory=None, prefix=()):
    if directory is None:
        directory = BIN
    args = ["-nostdin", "-hide_banner", "-loglevel", "error"]
    if codec == "vaapi":
        args += ["-vaapi_device", "/dev/dri/renderD128"]
    args += ["-f", "lavfi", "-i", "color=size=320x180:rate=5", "-frames:v", "5"]
    if codec == "vaapi":
        args += ["-vf", "format=nv12,hwupload"]
    subprocess.run([*prefix, directory / "ffmpeg", *args, "-threads", "1", "-c:v", CODECS[codec],
                    "-f", "null", "-"], stdin=subprocess.DEVNULL, check=True, timeout=20)


class Worker:
    def __init__(self, cfg, secret):
        self.cfg = cfg
        self.secret = secret
        self.streams = self.jobs = self.connections = 0
        self.up = False
        self.remote_limit = 1
        self.remote_pause = (STATE / "remote-paused").exists()
        self.last_seen = self.last_activity = 0.
        self.activity = {}
        self.bytes = [0, 0]
        self.rates = [0, 0]
        self.backend = RUN / "encoder.sock"

    def accepting(self):
        return (self.up and self.streams < min(self.remote_limit,self.cfg.get("max_jobs",8))
                and not self.remote_pause and not (STATE / "paused").exists())

    def sign(self, *parts):
        return hmac.digest(self.secret, b"".join(parts), "sha256")

    async def monitor(self, reader, writer):
        if await reader.readexactly(3) != b"XS1":
            return
        nonce = secrets.token_bytes(32)
        writer.write(b"IXS1" + nonce)
        await writer.drain()
        if not hmac.compare_digest(await reader.readexactly(32), self.sign(b"expander/monitor/request/v1",nonce)):
            return
        self.last_seen = time.monotonic()
        payload = struct.pack("!BIQQ", self.accepting(), self.jobs, *self.rates)
        writer.write(payload + self.sign(b"expander/monitor/response/v1", nonce, payload))
        await writer.drain()
        verifier = await reader.readexactly(32)
        writer.write(self.sign(b"expander/activity/accept", nonce, verifier))
        await writer.drain()
        size = int.from_bytes(await reader.readexactly(4), "big")
        if size > 32768:
            return
        body = await reader.readexactly(size)
        if not hmac.compare_digest(await reader.readexactly(32), self.sign(b"expander/activity/v1",nonce,verifier,body)):
            return
        view = json.loads(body)
        if view.get("protocol") == 2 and type(view.get("drain")) is bool:
            limit = view.get("maxJobs",1)
            if type(limit) is int and 1 <= limit <= 8:
                self.remote_limit = limit
            pause = view["drain"]
            if pause != self.remote_pause:
                marker = STATE / "remote-paused"
                if pause:
                    marker.touch(mode=0o600)
                else:
                    marker.unlink(missing_ok=True)
                self.remote_pause = pause
            flags = int((STATE / "paused").exists()) | (int(pause) << 1)
            marker = RUN / "skip"
            try:
                token = marker.read_bytes()
            except FileNotFoundError:
                token = b""
            if token and view.get("skipProtocol")==1 and any(v.get("id")==token.hex() and v.get("canSkip") and not v.get("skipping") for v in view.get("videos", [])):
                flags |= 4
            else:
                token = b""
            status = bytes([flags, self.streams])
            writer.write(status + self.sign(b"expander/admission/v1",nonce,verifier,status))
            if token:
                writer.write(token + self.sign(b"expander/skip/v1",nonce,verifier,token))
            await writer.drain()
        self.activity = view
        self.last_activity = time.monotonic()

    async def copy(self, reader, writer, direction):
        while chunk := await reader.read(65536):
            writer.write(chunk)
            await writer.drain()
            self.bytes[direction] += len(chunk)
        if writer.can_write_eof():
            writer.write_eof()

    async def connection(self, reader, writer):
        admitted = False
        backend = None
        pipes = []
        counted = False
        try:
            if writer.get_extra_info("peername")[0] != self.cfg["assistant"] or self.connections >= 16:
                return
            self.connections += 1
            counted = True
            prefix = await asyncio.wait_for(reader.read(1), 2)
            if prefix == b"I":
                await asyncio.wait_for(self.monitor(reader, writer), 4)
                return
            if not prefix or not self.accepting():
                return
            self.streams += 1
            admitted = True
            upstream, backend = await asyncio.open_unix_connection(self.backend)
            backend.write(prefix)
            self.bytes[0] += 1
            pipes = [asyncio.create_task(self.copy(reader, backend, 0)),
                     asyncio.create_task(self.copy(upstream, writer, 1))]
            await asyncio.gather(*pipes)
        except (OSError, EOFError, ValueError, TimeoutError, asyncio.IncompleteReadError):
            pass
        finally:
            for task in pipes:
                task.cancel()
            for target in (backend, writer):
                if target is not None:
                    target.close()
            if admitted:
                self.streams -= 1
                self.jobs = min(self.jobs,self.streams)
            if counted:
                self.connections -= 1

    async def publish(self):
        previous = list(self.bytes)
        last = time.monotonic()
        while True:
            now = time.monotonic()
            elapsed = now - last
            if elapsed >= 0.9:
                self.rates = [round((curr - prev) / elapsed) for curr, prev in zip(self.bytes, previous)]
                previous = list(self.bytes)
                last = now
            value = dict(timestamp=time.time(), connected=now-self.last_seen<18 and self.last_seen>0,
                         ready=self.accepting(), jobs=self.jobs, streams=self.streams, rx=self.rates[0],
                         tx=self.rates[1], paused=(STATE/"paused").exists(), remote_paused=self.remote_pause,
                         codec=self.cfg["codec"], max_jobs=min(self.remote_limit,self.cfg.get("max_jobs",8)),
                         activity=self.activity if now-self.last_activity<18 else {})
            replace(RUN / "status.json", json.dumps(value).encode())
            await asyncio.sleep(1)

    async def logs(self, process):
        while line := await process.stderr.readline():
            if b"running ffmpeg [" in line and CODECS[self.cfg["codec"]].encode() in line:
                self.jobs = min(self.streams, self.jobs + 1)
            elif b"process exited with code " in line:
                self.jobs = max(0, self.jobs - 1)

    async def serve(self):
        probe(self.cfg["codec"])
        self.backend.unlink(missing_ok=True)
        env = dict(os.environ, FFMPEG_OVER_IP_SERVER_ADDRESS="unix:" + str(self.backend),
                   FFMPEG_OVER_IP_SERVER_AUTH_SECRET=self.secret.decode(), FFMPEG_OVER_IP_SERVER_LOG="stderr")
        process = await asyncio.create_subprocess_exec(BIN / "ffmpeg-over-ip-server", env=env,
                                                       stdin=subprocess.DEVNULL, stderr=asyncio.subprocess.PIPE)
        tasks = []
        try:
            for _ in range(100):
                if self.backend.is_socket():
                    break
                if process.returncode is not None:
                    raise RuntimeError("Encoder exited at startup")
                await asyncio.sleep(0.05)
            else:
                raise TimeoutError("Encoder did not start")
            server = await asyncio.start_server(self.connection, self.cfg["listen"], self.cfg["port"])
            async with server:
                self.up = True
                tasks = [asyncio.create_task(self.logs(process)), asyncio.create_task(self.publish()),
                         asyncio.create_task(process.wait())]
                done, _ = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
                for task in done:
                    task.result()
                raise RuntimeError("Encoder stopped")
        finally:
            self.up = False
            for task in tasks:
                task.cancel()
            if process.returncode is None:
                process.terminate()
                await process.wait()
            (RUN / "status.json").unlink(missing_ok=True)


def clock(value):
    return "—" if value is None else "%d:%02d" % divmod(max(0, round(value)), 60)


def main(*, mac=False):
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("command", nargs="?", default="help",
                     choices=["help","guide","serve","status","pair","pause","resume","check","skip"],
                     help="Use help for installation and troubleshooting. Only pair prints the private code.")
    cli.add_argument("--id", help="Transfer ID shown by status")
    cli.add_argument("--json", action="store_true", help="Print machine-readable status")
    args = cli.parse_args()
    if args.command in ("help", "guide"):
        guide(mac)
        return
    if args.json and args.command != "status" or args.id is not None and args.command != "skip":
        cli.error("Use --json only with status and --id only with skip.")
    cfg = settings()
    if args.command == "serve":
        asyncio.run(Worker(cfg, key()).serve())
    elif args.command == "pair":
        secret = key(create=False).decode("ascii")
        if sys.stdout.isatty():
            print("Private pairing code. Paste only into your trusted Immich Expander add-on.", file=sys.stderr)
        value = f"{cfg['listen']}:{cfg['port']}|{secret}|{cfg['codec']}"
        print("VT3." + base64.b64encode(value.encode()).decode())
    elif args.command == "check":
        probe(cfg["codec"])
        print("H.264 encoder OK:", cfg["codec"])
    elif args.command in ("pause", "resume"):
        marker = STATE / "paused"
        if args.command == "pause":
            marker.touch(mode=0o600)
            print("New jobs paused. Check status for remaining transfers.")
        else:
            marker.unlink(missing_ok=True)
            print("Local pause cleared.")
    else:
        hint = ("Run python3 expander_macos.py serve in another Terminal." if mac else
                "Check sudo systemctl status immich-expander and sudo journalctl -u immich-expander.")
        try:
            value = json.loads((RUN / "status.json").read_text())
        except (FileNotFoundError, json.JSONDecodeError):
            raise RuntimeError("No current encoder status. " + hint) from None
        if (not isinstance(value, dict) or type(value.get("timestamp")) not in (int, float)
                or not -1 <= time.time() - value["timestamp"] <= 8):
            raise RuntimeError("Service status is stale. " + hint)
        if args.command=="skip":
            view=value["activity"]
            jobs=[v for v in view.get("videos", []) if v.get("canSkip") and not v.get("skipping")
                  and (args.id is None or v["id"]==args.id)]
            if not value["connected"] or view.get("skipProtocol")!=1 or len(jobs)!=1:
                raise RuntimeError("Choose one active transfer from status with --id")
            token=bytes.fromhex(jobs[0]["id"])
            if len(token)!=16: raise ValueError("Invalid transfer ID")
            replace(RUN / "skip", token)
            print("Skip requested:",ascii(jobs[0]["name"]))
            return
        if args.json:
            print(json.dumps(value))
            return
        print(f"Encoder {value['codec']} | Home Assistant {'connected' if value['connected'] else 'offline'}")
        print(f"Ready {value['ready']} | jobs {value['jobs']} / {value.get('max_jobs',1)} | transfers {value['streams']} | "
              f"local pause {value['paused']} | remote pause {value['remote_paused']}")
        print(f"Receive {value['rx']/1024:.1f} KiB/s | send {value['tx']/1024:.1f} KiB/s")
        activity = value["activity"]
        for v in activity.get("videos", []):
            print(f"{v.get('id','')}  {ascii(v['name'])}  elapsed {clock(v.get('elapsed'))}  remaining ~{clock(v.get('eta'))}")
            if v.get("source_path"):
                print("  Original:", ascii(v["source_path"]))
        for a in activity.get("averages", []):
            print(f"{a['minutes']} min: {a['per_min']:.2f} videos/min, {a['realtime']:.2f}x realtime")
        for entry in activity.get("history", [])[:5]:
            print(f"{entry['result']}  {ascii(entry['name'])}  {clock(entry['elapsed'])}")
            if entry.get("source_path"):
                print("  Original:", ascii(entry["source_path"]))


if __name__ == "__main__":
    try:
        main()
    except PermissionError:
        sys.exit("Access denied. Use sudo immich-expander for local service controls.")
    except (KeyError, TypeError):
        sys.exit("Invalid client settings or status. Run immich-expander help.")
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
