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


def lan(value):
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
    cfg = json.loads(CONFIG.read_text())
    lan(cfg["listen"])
    lan(cfg["assistant"])
    if cfg["codec"] not in CODECS or not 1024 <= cfg["port"] <= 65535:
        raise ValueError("Invalid encoder settings")
    if type(cfg.get("max_jobs",8)) is not int or not 1 <= cfg.get("max_jobs",8) <= 8:
        raise ValueError("max_jobs must be an integer from 1 to 8")
    return cfg


def key():
    path = STATE / "pairing.key"
    if not path.exists():
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            pass
        else:
            with os.fdopen(fd, "wb") as stream:
                stream.write(base64.b64encode(secrets.token_bytes(32)))
    secret = path.read_bytes()
    if len(base64.b64decode(secret, validate=True)) != 32:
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


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("command", choices=["serve","status","pair","pause","resume","check","skip"])
    cli.add_argument("--id", help="Transfer ID shown by status")
    cli.add_argument("--json", action="store_true", help="Print machine-readable status")
    args = cli.parse_args()
    cfg = settings()
    if args.command == "serve":
        asyncio.run(Worker(cfg, key()).serve())
    elif args.command == "pair":
        secret = (STATE/"pairing.key").read_bytes().decode()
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
        value = json.loads((RUN / "status.json").read_text())
        if time.time() - value["timestamp"] > 8:
            raise RuntimeError("Service status is stale")
        if args.command=="skip":
            view=value["activity"]
            jobs=[v for v in view.get("videos", []) if v.get("canSkip") and (args.id is None or v["id"]==args.id)]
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
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
