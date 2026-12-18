#!/usr/bin/env python3
"""Immich Expander terminal companion for Linux and macOS."""
import argparse
import asyncio
import base64
import errno
import hmac
import http.client
import ipaddress
import json
import os
from pathlib import Path
import re
import secrets
import stat
import struct
import subprocess
import sys
import tempfile
import time

VERSION = "0.11.0"
AI_TASKS = ("clip", "face", "ocr")
AI_MAGIC = b"IXA1"
AI_MAX_IN = 16 * 1024 * 1024
AI_MAX_OUT = 8 * 1024 * 1024
AI_BOUNDARY = re.compile(rb"multipart/form-data;[ \t]*boundary=([\"']?)([-+_./:=?(),a-zA-Z0-9]{1,70})\1", re.I)
CONFIG = Path("/etc/immich-expander.json")
STATE = Path("/var/lib/immich-expander")
RUN = Path("/run/immich-expander")
BIN = Path("/opt/immich-expander-linux/encoder")
LAN = tuple(map(ipaddress.ip_network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")))
CODECS = {"vaapi": "h264_vaapi", "nvenc": "h264_nvenc", "x264": "libx264"}
_language = "en"
_explicit_language = False


def language():
    return _language


def tr(en, cs):
    return cs if language() == "cs" else en


class Parser(argparse.ArgumentParser):
    """Keep option names stable, including on hosts without Czech locale files."""
    def __init__(self, **kwargs):
        super().__init__(allow_abbrev=False, add_help=False, **kwargs)
        self._positionals.title = tr("commands", "příkazy")
        self._optionals.title = tr("options", "volby")
        self.add_argument("-h", "--help", action="help", help=tr("Show this help and exit", "Zobrazit nápovědu a skončit"))

    def format_help(self):
        return super().format_help().replace("usage: ", tr("usage: ", "použití: "), 1)

    def error(self, message):
        if message.startswith("argument "):
            option = message.split(":", 1)[0].split(" ", 1)[1]
            message = tr("Missing or invalid value for", "Chybí nebo je neplatná hodnota pro") + " " + option
        elif message.startswith("unrecognized arguments:"):
            message = tr("Unknown argument. Check --help.", "Neznámý argument. Použij --help.")
        self.exit(2, f"{self.prog}: {tr('error', 'chyba')}: {message}\n")


def add_language(parser):
    parser.add_argument("--lang", choices=("cs", "en"),
                        help=tr("Choose and save the interface language", "Vybrat a uložit jazyk rozhraní"))


def set_language(argv, config=None):
    """Choose a language before parsing help and command errors. Never open the pairing key."""
    global _language, _explicit_language
    locale = next((os.environ[k] for k in ("LC_ALL", "LC_MESSAGES", "LANG") if os.environ.get(k)), "en")
    _language = "cs" if locale.lower().replace("-", "_").split("_")[0].split(".")[0] == "cs" else "en"
    path = CONFIG if config is None else config
    try:
        saved = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
        if isinstance(saved, dict) and saved.get("language") in ("cs", "en"):
            _language = saved["language"]
    except (OSError, ValueError):
        # Offline help should remain available even if a profile needs repair.
        pass
    _explicit_language = False
    rest = []
    args = iter(argv)
    for arg in args:
        if arg == "--":
            rest.extend([arg, *args])
            break
        if arg == "--lang" or arg.startswith("--lang="):
            value = next(args, None) if arg == "--lang" else arg.partition("=")[2]
            if value not in ("cs", "en"):
                Parser().error(tr("Use --lang cs or --lang en.", "Použij --lang cs nebo --lang en."))
            _language = value
            _explicit_language = True
        else:
            rest.append(arg)
    return rest


def save_language(config=None):
    """Change one preference on an installed profile without touching the runtime or its credentials."""
    path = CONFIG if config is None else config
    if not _explicit_language or not path.is_file():
        return
    try:
        cfg = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(cfg, dict) or cfg.get("language") == language():
            return
        cfg["language"] = language()
        replace(path, json.dumps(cfg).encode(), mode=stat.S_IMODE(path.stat().st_mode) & 0o777)
    except (OSError, ValueError):
        print(tr("Language changed for this session only. Check settings and write permissions.",
                 "Jazyk se změnil jen pro toto spuštění. Zkontroluj nastavení a právo zápisu."), file=sys.stderr)


def friendly_error(error):
    """Do not echo private paths, URLs or subprocess commands on failure."""
    if isinstance(error, (json.JSONDecodeError, UnicodeError)):
        return tr("Cannot read settings or status. Check the JSON file.", "Nelze načíst nastavení nebo stav. Zkontroluj soubor JSON.")
    if isinstance(error, PermissionError):
        return tr("Access denied. Check file permissions.", "Přístup byl odepřen. Zkontroluj oprávnění k souborům.")
    if isinstance(error, FileNotFoundError):
        return tr("A required file or program is missing. Check the installation.",
                  "Chybí potřebný soubor nebo program. Zkontroluj instalaci.")
    if isinstance(error, (TimeoutError, subprocess.TimeoutExpired)):
        return tr("The operation timed out. Check the connection and the encoder.",
                  "Časový limit vypršel. Zkontroluj připojení a kodér.")
    if isinstance(error, subprocess.CalledProcessError):
        return tr("The command failed with exit code ", "Příkaz skončil s kódem ") + str(error.returncode)
    if isinstance(error, subprocess.SubprocessError):
        return tr("The external command failed.", "Spuštění externího příkazu se nezdařilo.")
    if isinstance(error, OSError):
        if error.errno == errno.EADDRINUSE:
            return tr("The port is in use. Choose another port.", "Port je obsazený. Vyber jiný port.")
        if error.errno == errno.ENOSPC:
            return tr("The disk is full. Free up space and try again.", "Disk je plný. Uvolni místo a zkus to znovu.")
        return tr("Cannot access the file or network. Check permissions and connectivity.",
                  "Nelze přistoupit k souboru nebo síti. Zkontroluj oprávnění a připojení.")
    return str(error)


def guide(mac=False):
    """Offline help must work without privileges, a running worker or a saved key."""
    cli = "python3 expander_macos.py" if mac else "sudo immich-expander"
    setup = cli + " setup" if mac else "sudo python3 install.py"
    if language() == "cs":
        start = (f"Spusť {cli} serve. Terminál nech otevřený.\n   Pro další příkazy otevři druhé okno."
                 if mac else "Služba systemd se spustí automaticky. Stav ověříš příkazem\n   sudo systemctl status immich-expander.")
        print(f"""Immich Expander {VERSION} | {"macOS" if mac else "Linux"} | Nastavení a nápověda

1. Připoj počítač k důvěryhodné soukromé síti. Ve složce s klientem spusť
   {setup} --assistant HA_IP
   Místo HA_IP zadej místní adresu IPv4 Home Assistantu bez http a portu.
   Volbou --listen PC_IP určíš adresu počítače a --port nastaví TCP port
   (výchozí 5050). S --max-jobs 1 začneš jedním videem.
2. {start}
3. V soukromém okně spusť {cli} pair. Kód lze použít opakovaně.
   V Immich Expanderu otevři Offloading > Zařízení a párování >
   Spárovat počítač. Vlož kód a vyber počítač. V části Připojení a párování
   vyzkoušej převod testovacího videa.
4. V části Offloading > Pravidla kódování přiřaď počítač a ulož pravidla.
   Průběh zobrazíš příkazem {cli} status.

Volitelné AI úlohy
  Nejdřív spusť Immich Machine Learning pro svou verzi na 127.0.0.1:13003.
  Pro AI vyžaduje klient balíček cryptography pro Python. Viz README.md.
  {cli} ai --tasks clip,face,ocr --max-ai 1
  {cli} ai              Zkontrolovat spojení a uložené volby
  {cli} ai --tasks off  Vypnout AI a zachovat převody videí
  clip = chytré vyhledávání, face = detekce obličejů, ocr = čtení textu

Řešení problémů
  Bez spojení    Zkontroluj adresy a port. Ve firewallu povol jen Home
                 Assistant. Neotvírej port do internetu. Po změně adresy,
                 portu nebo kodeku aktualizuj párování.
  Žádná videa    Ověř obě pozastavení, pořadí, volná místa a frontu
                 Immichu. Platí nižší z limitů. Kodér musí podporovat H.264.
  Chyba kodéru   Příkaz {cli} check otestuje pět snímků.
  Aktualizace    Pozastav příjem a počkej na dokončení všech přenosů i úloh.

Příkazy
  help | guide | status [--json] | check | pair | pause | resume | skip --id ID
  Volbou --lang cs nebo --lang en změníš jazyk. Po instalaci se volba uloží.
  Místní pauzu zrušíš příkazem resume, vzdálenou přímo v doplňku.
  Příkaz skip přeskočí jeden převod. Nesdílej párovací kód ani soukromé cesty.""")
        return
    start = (f"Run {cli} serve and keep that Terminal open. Use another Terminal for commands."
             if mac else "The systemd worker starts automatically. Check sudo systemctl status immich-expander.")
    print(f"""Immich Expander {VERSION} | {"macOS" if mac else "Linux"} setup and help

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

Optional AI tasks
  Run a matching Immich Machine Learning service on 127.0.0.1:13003.
  AI requires the Python cryptography package. See README.md.
  {cli} ai --tasks clip,face,ocr --max-ai 1
  {cli} ai              Check the service and saved choices
  {cli} ai --tasks off  Disable AI while keeping video enabled
  clip = smart search, face = face detection, ocr = text extraction

Troubleshooting
  No connection    Check the addresses and TCP port. Permit only Home Assistant
                   in the LAN firewall. Never forward the port to the internet.
                   If the PC address, port or codec changed, update the pairing.
  No new videos    Check both pauses, priority, available slots and the Immich
                   queue. A lower local job limit wins. The PC needs compatible H.264.
  Encoder failure  Run {cli} check to test five frames locally.
  Before updating  Pause new jobs and wait until jobs and transfers are both zero.

Commands: help | guide | status [--json] | check | pair | pause | resume | skip --id ID
Use --lang cs or --lang en to change language. Installed clients save your choice.
Use {cli} resume to clear the local pause. Clear a remote pause in the add-on.
Skip affects one active conversion. Keep pairing codes and private paths out of logs.""")


def first_run(mac=False):
    """Never start an installation from redirected input or a default answer."""
    guide(mac)
    if not (sys.stdin.isatty() and sys.stdout.isatty()):
        return None
    try:
        while True:
            answer = input(tr("\nHome Assistant LAN IPv4 (Enter to cancel): ",
                              "\nMístní adresa IPv4 Home Assistantu (Enter zruší instalaci): ")).strip()
            if not answer:
                return None
            try:
                address = lan(answer)
                break
            except ValueError:
                print(tr("Type the private IPv4 address only, for example 10.0.0.10.",
                         "Zadej jen soukromou adresu IPv4, například 10.0.0.10."))
        effect = (tr("save the configuration", "uložit nastavení") if mac else
                  tr("enable and start the systemd worker", "povolit a spustit službu systemd"))
        print(tr(f"Allow Home Assistant at {address} on TCP 5050. Limit this computer to one video.",
                 f"Povolit připojení z adresy {address} na port TCP 5050. Nejvýše jedno video současně."))
        answer = input(tr(f"Install the verified encoder and {effect}? [y/N] ",
                          f"Nainstalovat ověřený kodér a {effect}? [a/N] ")).strip().lower()
        if answer in ("y", "yes") or (language() == "cs" and answer in ("a", "ano")):
            return address
    except (EOFError, KeyboardInterrupt):
        print()
    return None


def lan(value):
    try:
        ip = ipaddress.IPv4Address(value) if isinstance(value, str) else None
    except ipaddress.AddressValueError:
        ip = None
    if ip is None or not any(ip in net for net in LAN):
        raise ValueError(tr("Choose a private LAN IPv4 address", "Zadej soukromou adresu IPv4 v místní síti."))
    return str(ip)


def replace(path, data, *, mode=None):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as out:
        try:
            out.write(data)
            out.flush()
            if mode is not None:
                os.chmod(out.name, mode)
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
        cfg = json.loads(CONFIG.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise RuntimeError(tr("Client not configured. Run the help command for setup steps.",
                              "Klient není nastavený. Příkaz help zobrazí postup nastavení.")) from None
    if not isinstance(cfg, dict) or not isinstance(cfg.get("codec"), str) or cfg["codec"] not in CODECS:
        raise ValueError(tr("Invalid codec in the saved settings. Run help for setup steps.",
                            "V nastavení je neplatný kodek. Zobraz postup příkazem help."))
    if lan(cfg.get("listen")) == lan(cfg.get("assistant")):
        raise ValueError(tr("The encoder and Home Assistant must have different LAN addresses.",
                            "Kodér a Home Assistant musí mít různé adresy v místní síti."))
    if type(cfg.get("port")) is not int or not 1024 <= cfg["port"] <= 65535:
        raise ValueError(tr("Choose a TCP port from 1024 to 65535.", "Vyber port TCP od 1024 do 65535."))
    if type(cfg.get("max_jobs",8)) is not int or not 1 <= cfg.get("max_jobs",8) <= 8:
        raise ValueError(tr("max_jobs must be an integer from 1 to 8", "max_jobs musí být celé číslo od 1 do 8."))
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
        raise RuntimeError(tr("Pairing key missing. Check setup and start the encoder before pairing.",
                              "Chybí párovací klíč. Zkontroluj nastavení a před párováním spusť kodér.")) from None
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_mode & 0o077:
            raise RuntimeError(tr("Expected a private pairing.key file (mode 600). Check the file permissions.",
                                  "Zkontroluj oprávnění souboru pairing.key. Přístup má mít jen vlastník (režim 600)."))
        secret = stream.read(45)
    try:
        valid = len(secret) == 44 and len(base64.b64decode(secret, validate=True)) == 32
    except ValueError:
        valid = False
    if not valid:
        raise ValueError(tr("Invalid pairing key", "Neplatný párovací klíč."))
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
                    "-f", "null", "-"], stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True, timeout=20)


def ai_settings(cfg):
    names, limit = cfg.get("ai_tasks", []), cfg.get("max_ai", 1)
    if (not isinstance(names, list) or not all(n in AI_TASKS for n in names)
            or len(names) != len(set(names)) or type(limit) is not int or not 1 <= limit <= 8):
        raise ValueError(tr("Invalid AI settings. Review ai_tasks and max_ai.",
                            "Neplatné nastavení AI. Zkontroluj ai_tasks a max_ai."))
    return [i for i, name in enumerate(AI_TASKS, 1) if name in names], limit


def ai_crypto():
    try:
        from cryptography.hazmat.primitives.ciphers.aead import AESGCM
        from cryptography.exceptions import InvalidTag
    except (ImportError, OSError):
        raise RuntimeError(tr("AI requires Python cryptography. Install it in the client's Python environment.",
                              "Pro AI nainstaluj knihovnu cryptography do prostředí Pythonu, kde klient běží.")) from None
    return AESGCM, InvalidTag


def ai_http(content_type=None, body=None):
    """No user-controlled URLs, redirects, proxy settings, logs or files."""
    ping = content_type is None
    timeout = 2 if ping else 120
    con = http.client.HTTPConnection("127.0.0.1", 13003, timeout=timeout)
    try:
        if ping:
            con.request("GET", "/ping")
        else:
            con.request("POST", "/predict", body=body, headers={"Content-Type": content_type})
        with con.getresponse() as response:
            if response.status != 200:
                return (response.status if response.status in (429, 503) else 502), b""
            if ping:
                return (200 if response.read(64).strip() in (b"pong", b'"pong"') else 502), b""
            data = response.read(AI_MAX_OUT - 1)
            if (not data or len(data) > AI_MAX_OUT - 2 or response.length
                    or response.headers.get_content_type() != "application/json"):
                return 502, b""
            return 200, data
    except (http.client.HTTPException, OSError, ValueError):
        return 503, b""
    finally:
        con.close()


def ai_command(cfg, args):
    if args.tasks is not None:
        cfg["ai_tasks"] = [] if args.tasks == "off" else args.tasks.split(",")
    if args.max_ai is not None:
        cfg["max_ai"] = args.max_ai
    tasks, limit = ai_settings(cfg)
    if tasks:
        ai_crypto()
    if args.tasks is not None or args.max_ai is not None:
        replace(CONFIG, json.dumps(cfg).encode(), mode=stat.S_IMODE(CONFIG.stat().st_mode) & 0o777)
    if not tasks:
        print(tr("AI is disabled on this computer.", "AI je na tomto počítači vypnutá."))
        return
    print(tr("Enabled AI tasks", "Povolené úlohy AI"), ", ".join(AI_TASKS[i-1] for i in tasks))
    print(tr("Concurrent AI limit", "Limit souběžných úloh AI"), limit)
    if (STATE / "paused").exists():
        print(tr("Local pause is active. Run resume to accept new jobs.",
                 "Je zapnutá místní pauza. Příjem úloh povolíš příkazem resume."))
    if ai_http()[0] != 200:
        raise RuntimeError(tr("AI settings saved, but Immich Machine Learning is unavailable on 127.0.0.1:13003.",
                              "Nastavení AI je uložené, služba Immich Machine Learning na 127.0.0.1:13003 není dostupná."))
    print(tr("Immich Machine Learning is responding.", "Immich Machine Learning odpovídá."))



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
        self.ai_active = self.ai_done = self.ai_bytes = 0

    def accepting(self):
        return (self.up and self.streams < min(self.remote_limit,self.cfg.get("max_jobs",8))
                and not self.remote_pause and not (STATE / "paused").exists())

    def sign(self, *parts):
        return hmac.digest(self.secret, b"".join(parts), "sha256")

    def ai_config(self):
        # Read atomically replaced settings on every request. Fail closed for AI only.
        try:
            return ai_settings(json.loads(CONFIG.read_text(encoding="utf-8")))
        except (OSError, ValueError, AttributeError, RecursionError):
            return [], 1

    async def ai_request(self, data):
        tasks, limit = self.ai_config()
        enabled = bool(tasks) and self.up and not (STATE / "paused").exists()
        if data == b"\0":
            ready = enabled and (await asyncio.to_thread(ai_http))[0] == 200
            return 200, json.dumps(dict(ready=ready, tasks=tasks, active=self.ai_active, limit=limit)).encode()
        if not enabled or data[0] not in tasks:
            return 403, b""
        if self.ai_active >= limit:
            return 429, b""
        offset = 3 + int.from_bytes(data[1:3], "big")
        if offset > 128 or len(data) <= offset:
            return 403, b""
        content_type = data[3:offset]
        boundary = AI_BOUNDARY.fullmatch(content_type)
        if not boundary or not data.startswith(b"--" + boundary[2] + b"\r\n", offset):
            return 403, b""
        self.ai_active += 1
        try:
            status, body = await asyncio.to_thread(ai_http, content_type.decode("ascii"), memoryview(data)[offset:])
            if status == 200:
                self.ai_done += 1
            return status, body
        finally:
            self.ai_active -= 1

    async def ai_connection(self, reader, writer):
        try:
            aes, invalid_tag = ai_crypto()
        except RuntimeError:
            return
        nonce = secrets.token_bytes(32)
        writer.write(AI_MAGIC + nonce)
        await asyncio.wait_for(writer.drain(), 3)
        size = int.from_bytes(await asyncio.wait_for(reader.readexactly(4), 5), "big")
        # A separate byte budget bounds memory even before the peer is authenticated.
        if not 17 <= size <= AI_MAX_IN + 16 or self.ai_bytes + size > 3 * AI_MAX_IN:
            return
        self.ai_bytes += size
        try:
            cipher = aes(self.sign(b"expander/ai/v1", nonce))
            payload = await asyncio.wait_for(reader.readexactly(size), 30)
            try:
                request = cipher.decrypt(bytes(12), payload, AI_MAGIC)
            except invalid_tag:
                return
            del payload
            self.last_seen = time.monotonic()
            status, body = await self.ai_request(request)
            del request
            if len(body) > AI_MAX_OUT - 2:
                status, body = 502, b""
            response = cipher.encrypt(bytes(11) + b"\x01", struct.pack("!H", status) + body, AI_MAGIC)
            writer.write(struct.pack("!I", len(response)))
            writer.write(response)
            await asyncio.wait_for(writer.drain(), 15)
        finally:
            self.ai_bytes -= size


    async def monitor(self, reader, writer):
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
                magic = prefix + await asyncio.wait_for(reader.readexactly(3), 2)
                if magic == b"IXS1":
                    await asyncio.wait_for(self.monitor(reader, writer), 4)
                elif magic == AI_MAGIC:
                    await self.ai_connection(reader, writer)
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
        except (OSError, EOFError, ValueError, TimeoutError, asyncio.TimeoutError, asyncio.IncompleteReadError):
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
            tasks, limit = self.ai_config()
            if tasks or self.ai_active or self.ai_done:
                value["ai"] = dict(tasks=[AI_TASKS[t-1] for t in tasks], limit=limit,
                                   active=self.ai_active, completed=self.ai_done)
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
                    raise RuntimeError(tr("Encoder exited at startup", "Kodér se ukončil při spuštění."))
                await asyncio.sleep(0.05)
            else:
                raise TimeoutError(tr("Encoder did not start", "Kodér se včas nespustil."))
            server = await asyncio.start_server(self.connection, self.cfg["listen"], self.cfg["port"])
            async with server:
                self.up = True
                tasks = [asyncio.create_task(self.logs(process)), asyncio.create_task(self.publish()),
                         asyncio.create_task(process.wait())]
                done, _ = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
                for task in done:
                    task.result()
                raise RuntimeError(tr("Encoder stopped", "Kodér se zastavil."))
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


def print_status(value):
    def number(n, places):
        formatted = f"{n:.{places}f}"
        return formatted.replace(".", ",") if language() == "cs" else formatted

    def yes(flag):
        return tr("yes", "ano") if flag else tr("no", "ne")

    connection = tr("connected", "připojen") if value["connected"] else tr("offline", "odpojen")
    print(f"{tr('Encoder', 'Kodér')} {value['codec']} | Home Assistant {connection}")
    print(f"{tr('Ready', 'Připraven')} {yes(value['ready'])} | "
          f"{tr('jobs', 'úlohy')} {value['jobs']} / {value.get('max_jobs', 1)} | "
          f"{tr('transfers', 'přenosy')} {value['streams']}")
    print(f"{tr('Local pause', 'Místní pauza')} {yes(value['paused'])} | "
          f"{tr('remote pause', 'vzdálená pauza')} {yes(value['remote_paused'])}")
    print(f"{tr('Receive', 'Příjem')} {number(value['rx']/1024, 1)} KiB/s | "
          f"{tr('send', 'odesílání')} {number(value['tx']/1024, 1)} KiB/s")
    if "ai" in value:
        ai = value["ai"]
        print(f"AI {', '.join(ai['tasks']) or '—'} | {tr('active', 'aktivní')} {ai['active']} / {ai['limit']} | "
              f"{tr('completed', 'dokončeno')} {ai['completed']}")
    activity = value["activity"]
    videos = activity.get("videos", [])
    if not videos:
        print(tr("No active videos reported.", "Nejsou hlášeny žádné aktivní převody."))
    for v in videos:
        print(f"{v.get('id', '')}  {v['name']!r}")
        print(f"  {tr('Elapsed', 'Uplynulo')} {clock(v.get('elapsed'))}  "
              f"{tr('remaining', 'zbývá')} ~{clock(v.get('eta'))}")
        if v.get("source_path"):
            print(tr("  Original:", "  Originál:"), repr(v["source_path"]))
    for a in activity.get("averages", []):
        print(f"{a['minutes']} min: {number(a['per_min'], 2)} {tr('videos/min', 'videí/min')}, "
              f"{number(a['realtime'], 2)}× {tr('realtime', 'rychlost přehrávání')}")
    # Keep wire identifiers in diagnostics and JSON. Only label common results in the terminal.
    labels = {"Done": tr("Done", "Dokončeno"), "Skipped": tr("Skipped", "Přeskočeno"),
              "Cancelled": tr("Cancelled", "Zrušeno"), "WaitTimeout": tr("Wait timed out", "Čekání vypršelo"),
              "Unsupported": tr("Unsupported", "Nepodporováno")}
    for entry in activity.get("history", [])[:5]:
        result = labels.get(entry["result"], entry["result"])
        print(f"{result}  {entry['name']!r}  {clock(entry['elapsed'])}")
        if entry.get("source_path"):
            print(tr("  Original:", "  Originál:"), repr(entry["source_path"]))


def main(*, mac=False):
    argv = set_language(sys.argv[1:])
    cli = Parser(description=tr(__doc__, "Konzolový klient Immich Expanderu pro Linux a macOS."))
    add_language(cli)
    cli.add_argument("command", nargs="?", default="help",
                     choices=["help","guide","serve","status","pair","pause","resume","check","skip","ai"],
                     help=tr("Use help for installation and troubleshooting. Only pair prints the private code.",
                             "Příkaz help popisuje instalaci a řešení problémů. Jen pair zobrazí soukromý kód."))
    cli.add_argument("--id", help=tr("Transfer ID shown by status", "ID přenosu z příkazu status"))
    cli.add_argument("--json", action="store_true", help=tr("Print machine-readable status", "Vypsat stav ve formátu JSON"))
    cli.add_argument("--tasks", metavar="clip,face,ocr|off",
                     help=tr("Comma-separated AI tasks or off", "Úlohy AI oddělené čárkou, nebo off pro vypnutí"))
    cli.add_argument("--max-ai", type=int, choices=range(1, 9), metavar="1–8",
                     help=tr("Maximum concurrent AI tasks", "Nejvyšší počet souběžných úloh AI"))
    args = cli.parse_args(argv)
    if args.command != "ai" and (args.tasks is not None or args.max_ai is not None):
        cli.error(tr("Use --tasks and --max-ai only with ai.", "Volby --tasks a --max-ai patří k příkazu ai."))
    if args.json and args.command != "status" or args.id is not None and args.command != "skip":
        cli.error(tr("Use --json only with status and --id only with skip.",
                     "Volbu --json použij jen s příkazem status a --id jen s příkazem skip."))
    save_language()
    if args.command in ("help", "guide"):
        guide(mac)
        return
    cfg = settings()
    if args.command == "serve":
        asyncio.run(Worker(cfg, key()).serve())
    elif args.command == "ai":
        ai_command(cfg, args)
    elif args.command == "pair":
        secret = key(create=False).decode("ascii")
        if sys.stdout.isatty():
            print(tr("Private pairing code. Paste only into your trusted Immich Expander add-on.",
                     "Soukromý párovací kód vlož jen do svého doplňku Immich Expander."), file=sys.stderr)
        value = f"{cfg['listen']}:{cfg['port']}|{secret}|{cfg['codec']}"
        print("VT3." + base64.b64encode(value.encode()).decode())
    elif args.command == "check":
        probe(cfg["codec"])
        print(tr("H.264 encoder OK:", "Kodér H.264 funguje:"), cfg["codec"])
    elif args.command in ("pause", "resume"):
        marker = STATE / "paused"
        if args.command == "pause":
            marker.touch(mode=0o600)
            print(tr("New jobs paused. Check status for remaining transfers.",
                     "Příjem úloh je pozastavený. Zbývající přenosy zobrazíš příkazem status."))
        else:
            marker.unlink(missing_ok=True)
            print(tr("Local pause cleared.", "Místní pauza byla zrušena."))
    else:
        hint = (tr("Run python3 expander_macos.py serve in another Terminal.",
                   "V dalším okně Terminálu spusť python3 expander_macos.py serve.") if mac else
                tr("Check sudo systemctl status immich-expander and sudo journalctl -u immich-expander.",
                   "Zkontroluj sudo systemctl status immich-expander a sudo journalctl -u immich-expander."))
        try:
            value = json.loads((RUN / "status.json").read_text(encoding="utf-8"))
        except (FileNotFoundError, json.JSONDecodeError):
            raise RuntimeError(tr("No current encoder status. ", "Stav kodéru není dostupný. ") + hint) from None
        if (not isinstance(value, dict) or type(value.get("timestamp")) not in (int, float)
                or not -1 <= time.time() - value["timestamp"] <= 8):
            raise RuntimeError(tr("Service status is stale. ", "Stav služby je zastaralý. ") + hint)
        if args.command=="skip":
            view=value["activity"]
            jobs=[v for v in view.get("videos", []) if v.get("canSkip") and not v.get("skipping")
                  and (args.id is None or v["id"]==args.id)]
            if not value["connected"] or view.get("skipProtocol")!=1 or len(jobs)!=1:
                raise RuntimeError(tr("Choose one active transfer from status with --id",
                                      "Pomocí --id vyber jeden aktivní přenos z výpisu status."))
            try:
                token=bytes.fromhex(jobs[0]["id"])
            except ValueError:
                token=b""
            if len(token)!=16:
                raise ValueError(tr("Invalid transfer ID", "Neplatné ID přenosu."))
            replace(RUN / "skip", token)
            print(tr("Skip requested:", "Odeslán požadavek na přeskočení:"), repr(jobs[0]["name"]))
            return
        if args.json:
            print(json.dumps(value))
            return
        print_status(value)


if __name__ == "__main__":
    try:
        main()
    except PermissionError:
        sys.exit(tr("Access denied. Use sudo immich-expander for local service controls.",
                    "Přístup byl odepřen. Pro ovládání služby použij sudo immich-expander."))
    except (KeyError, TypeError, AttributeError):
        sys.exit(tr("Invalid client settings or status. Run immich-expander help.",
                    "Neplatné nastavení nebo stav klienta. Spusť immich-expander help."))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(friendly_error(exc))
