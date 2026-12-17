# Test-only polling reference from Immich Expander 0.14.2, verified against 0.20.3.
# https://github.com/Jirkas-prog/home-assistant-addons/blob/main/video_tunnel/monitor.py
"""Authenticated live readings from paired desktop encoders, held only in memory."""
import hmac
import ipaddress
import json
import secrets
import socket
import struct
import time

MAGIC = b"IXS1"
REQUEST = b"expander/monitor/request/v1"
RESPONSE = b"expander/monitor/response/v1"
PAYLOAD = struct.Struct("!BIQQ")
TAILNET = ipaddress.ip_network("100.64.0.0/10")


def is_tailnet(host):
    try:
        return ipaddress.ip_address(host) in TAILNET
    except ValueError:
        return False


def budgets(host):
    """TCP connect, signed status, optional activity. The router only needs the first two."""
    return (3.25, 6.0, 6.0) if is_tailnet(host) else (1.5, 2.5, 2.5)


def send(sock, data, deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError
    sock.settimeout(remaining)
    sock.sendall(data)


def read_exact(sock, size, deadline):
    data = bytearray()
    while len(data) < size:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError
        sock.settimeout(remaining)
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise EOFError
        data.extend(chunk)
    return bytes(data)


def poll(peer, activity=None):
    host, port = peer["address"].rsplit(":", 1)
    key = peer["secret"].encode("ascii")
    connect_timeout, auth_timeout, activity_timeout = budgets(host)
    try:
        sock = socket.create_connection((host, int(port)), timeout=connect_timeout)
    except OSError:
        return {"state": "offline"}
    with sock:
        try:
            started = time.monotonic()
            deadline = started + auth_timeout
            send(sock, MAGIC, deadline)
            if read_exact(sock, 4, deadline) != MAGIC:
                return {"state": "unsupported"}
            challenge = read_exact(sock, 32, deadline)
            rtt_ms = round((time.monotonic() - started) * 1000)
            send(sock, hmac.digest(key, REQUEST + challenge, "sha256"), deadline)
            try:
                data = read_exact(sock, PAYLOAD.size, deadline)
                signature = read_exact(sock, 32, deadline)
            except EOFError:
                # Clients reject an incorrect proof by closing cleanly before
                # sending signed status. A transport timeout remains offline.
                return {"state": "unverified"}
            if not hmac.compare_digest(signature, hmac.digest(key, RESPONSE + challenge + data, "sha256")):
                return {"state": "unverified"}
            ready, jobs, pc_rx, pc_tx = PAYLOAD.unpack(data)
            if ready not in (0, 1):
                return {"state": "unverified"}
            verified = time.monotonic()
            admission = {}
            if activity is not None:
                # The previous signed status remains meaningful for older clients that
                # close without accepting activity. Never infer successful sync from it.
                admission.update(_verifiedAt=verified, rttMs=rtt_ms, activitySynced=False)
                # The desktop has proved its identity before it receives any video names.
                view = dict(activity)
                if "history" in view:
                    view["history"] = list(view["history"])
                while True:
                    body = json.dumps(view, ensure_ascii=True, separators=(",", ":"), allow_nan=False).encode()
                    if len(body) <= 32768 or not view.get("history"): break
                    view["history"].pop()
                if len(body) <= 32768:
                    verifier = secrets.token_bytes(32)
                    try:
                        deadline = time.monotonic() + activity_timeout
                        send(sock, verifier, deadline)
                        confirmation = read_exact(sock, 32, deadline)
                        expected = hmac.digest(key, b"expander/activity/accept" + challenge + verifier, "sha256")
                        if not hmac.compare_digest(confirmation, expected):
                            return {"state": "unverified"}
                        proof = hmac.digest(key, b"expander/activity/v1" + challenge + verifier + body, "sha256")
                        send(sock, struct.pack("!I",len(body)) + body + proof, deadline)
                        if view.get("protocol")==2:
                            reply = read_exact(sock, 2, deadline)
                            tag = read_exact(sock, 32, deadline)
                            expected = hmac.digest(key,b"expander/admission/v1"+challenge+verifier+reply,"sha256")
                            if not hmac.compare_digest(expected,tag) or reply[0] > 7:
                                return {"state": "unverified"}
                            admission.update(localDrain=bool(reply[0]&1), remoteDrain=bool(reply[0]&2),
                                             streams=reply[1], activitySynced=True)
                            if reply[0]&3 or reply[1] >= view.get("maxJobs", 8):
                                ready = 0
                            if view.get("skipProtocol")==1 and reply[0]&4:
                                job = read_exact(sock,16,deadline)
                                tag = read_exact(sock,32,deadline)
                                proof = hmac.digest(key,b"expander/skip/v1"+challenge+verifier+job,"sha256")
                                if not hmac.compare_digest(proof,tag):
                                    return {"state": "unverified"}
                                offered = {v["id"] for v in view["videos"] if v.get("canSkip")}
                                if job.hex() in offered:
                                    admission["skipJob"]=job.hex()
                    except (EOFError, OSError):
                        pass  # Desktop 0.2 closes after its normal status response.
            return {"state": "connected", "ready": bool(ready), "jobs": jobs,
                    "send": pc_rx, "receive": pc_tx, **admission}
        except (OSError, EOFError):
            # A timeout/reset is not evidence that a signature was invalid. Fail
            # closed for the router instead of triggering its legacy fallback.
            return {"state": "offline"}
