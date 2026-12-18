"""The optional ML transport uses loopback sockets and synthetic data only."""
import asyncio
import hmac
import http.server
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

import expander


class AiSettings(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        for obj, value in (("CONFIG", root / "config.json"), ("STATE", root), ("RUN", root)):
            ctx = patch.object(expander, obj, value)
            ctx.start()
            self.addCleanup(ctx.stop)
        self.addCleanup(expander.set_language, [])
        self.base = dict(assistant="10.0.0.1", listen="10.0.0.2", port=5050, codec="vaapi", max_jobs=2)
        expander.CONFIG.write_text(json.dumps(self.base))
        expander.CONFIG.chmod(0o644)

    def cli(self, *args):
        with patch.object(sys, "argv", ["expander", *args]), patch("sys.stdout", new_callable=io.StringIO) as out:
            expander.main()
            return out.getvalue()

    def test_explicit_opt_in_and_hot_changes_preserve_video(self):
        self.assertIn("disabled", self.cli("ai", "--lang", "en"))
        with patch.object(expander, "ai_crypto"), patch.object(expander, "ai_http", return_value=(200, b"")):
            text = self.cli("ai", "--tasks", "clip,face,ocr", "--max-ai", "2", "--lang", "cs")
            self.assertIn("Povolené úlohy AI", text)
            self.assertIn("odpovídá", self.cli("ai"))
            self.assertEqual(expander.ai_settings(expander.settings()), ([1, 2, 3], 2))
            self.assertIn("Enabled AI tasks", self.cli("ai", "--tasks", "ocr", "--lang", "en"))
            self.assertEqual(expander.ai_settings(expander.settings()), ([3], 2))
            self.assertIn("disabled", self.cli("ai", "--tasks", "off"))
        for k, v in self.base.items():
            self.assertEqual(expander.settings()[k], v)
        self.assertFalse((expander.STATE / "pairing.key").exists())
        self.assertEqual(expander.CONFIG.stat().st_mode & 0o777, 0o644)

    def test_invalid_profiles_do_not_enable_ai(self):
        for cfg in [{"ai_tasks": "clip"}, {"ai_tasks": ["unknown"]}, {"max_ai": True},
                    {"max_ai": 0}, {"max_ai": 9}, {"ai_tasks": ["clip", "clip"]}]:
            with self.assertRaises(ValueError):
                expander.ai_settings(cfg)
        before = expander.CONFIG.read_bytes()
        with self.assertRaises(ValueError):
            self.cli("ai", "--tasks", "clip,admin")
        self.assertEqual(before, expander.CONFIG.read_bytes())
        with patch.object(expander, "ai_crypto", side_effect=RuntimeError("dependency not present")):
            with self.assertRaisesRegex(RuntimeError, "dependency"):
                self.cli("ai", "--tasks", "clip")
            self.assertEqual(before, expander.CONFIG.read_bytes())
            self.cli("ai", "--tasks", "off")

    def test_video_commands_reject_unrelated_ai_options(self):
        with patch("sys.stderr", new_callable=io.StringIO), self.assertRaises(SystemExit):
            self.cli("pair", "--tasks", "clip")


class AiTransport(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        try:
            self.aes, _ = expander.ai_crypto()
        except RuntimeError as err:
            self.skipTest(str(err))
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for obj, value in (("CONFIG", self.root / "settings"), ("STATE", self.root)):
            ctx = patch.object(expander, obj, value)
            ctx.start()
            self.addCleanup(ctx.stop)
        self.secret = b"test credential for the paired AI endpoint"
        self.worker = expander.Worker({"assistant": "127.0.0.1"}, self.secret)
        self.worker.up = True
        self.configure(["clip", "ocr"])
        self.server = await asyncio.start_server(self.worker.connection, "127.0.0.1", 0)
        self.port = self.server.sockets[0].getsockname()[1]
        self.addAsyncCleanup(self.server.wait_closed)
        self.addCleanup(self.server.close)
        self.mime = b"multipart/form-data; boundary=example-123"
        self.body = b'--example-123\r\nContent-Disposition: form-data; name="text"\r\n\r\nsample\r\n--example-123--\r\n'
        self.payload = struct.pack("!BH", 1, len(self.mime)) + self.mime + self.body

    def configure(self, tasks):
        expander.CONFIG.write_text(json.dumps({"ai_tasks": tasks, "max_ai": 1}))

    async def query(self, raw, *, bad_key=False, oversize=False):
        reader, writer = await asyncio.open_connection("127.0.0.1", self.port)
        try:
            writer.write(b"IXA1")
            self.assertEqual(await reader.readexactly(4), b"IXA1")
            nonce = await reader.readexactly(32)
            cipher = self.aes(hmac.digest(b"wrong" if bad_key else self.secret, b"expander/ai/v1"+nonce, "sha256"))
            request = cipher.encrypt(b"\0"*12, raw, b"IXA1")
            writer.write(struct.pack("!I", (16 << 20) + 17) if oversize else struct.pack("!I", len(request)) + request)
            await writer.drain()
            if bad_key or oversize:
                self.assertEqual(await reader.read(1), b"")
                return None
            size, = struct.unpack("!I", await reader.readexactly(4))
            plain = cipher.decrypt(b"\0"*11+b"\x01", await reader.readexactly(size), b"IXA1")
            return int.from_bytes(plain[:2], "big"), plain[2:]
        finally:
            writer.close()
            await writer.wait_closed()

    async def test_authenticated_request_disabled_task_and_live_settings(self):
        with patch.object(expander, "ai_http", return_value=(200, b'{"ok":true}')) as call:
            code, status = await self.query(b"\0")
            self.assertEqual((code, json.loads(status)), (200, {"ready": True, "tasks": [1,3], "active": 0, "limit": 1}))
            call.reset_mock()
            self.assertEqual(await self.query(self.payload), (200, b'{"ok":true}'))
            call.assert_called_once_with(self.mime.decode(), self.body)
            self.assertEqual(self.worker.ai_done, 1)
            call.reset_mock()
            self.assertEqual(await self.query(b"\2"+self.payload[1:]), (403, b""))
            self.configure(["face"])
            self.assertEqual(await self.query(self.payload), (403, b""))
            call.assert_not_called()
            self.assertEqual((await self.query(b"\2"+self.payload[1:]))[0], 200)
            self.assertEqual(self.worker.ai_active, 0)
            self.assertTrue(self.worker.accepting())

    async def test_forgery_oversize_malformed_content_type_and_paused(self):
        with patch.object(expander, "ai_http") as call:
            await self.query(self.payload, bad_key=True)
            await self.query(self.payload, oversize=True)
            for raw in (b"\1", b"\0bad", b"\4", self.payload.replace(b"123", b"\r\nX", 1),
                        self.payload.replace(b"--example", b"--invalid", 1)):
                self.assertEqual(await self.query(raw), (403, b""))
            (self.root / "paused").touch()
            self.assertEqual(await self.query(self.payload), (403, b""))
            self.assertFalse(json.loads((await self.query(b"\0"))[1])["ready"])
            (self.root / "paused").unlink()
            expander.CONFIG.write_text("{invalid")
            self.assertFalse(json.loads((await self.query(b"\0"))[1])["ready"])
            self.assertEqual(await self.query(self.payload), (403, b""))
            call.assert_not_called()
            self.assertEqual(self.worker.ai_bytes, 0)

    async def test_one_slot_busy_without_blocking_monitor_or_video(self):
        wait, started = threading.Event(), threading.Event()

        def mock_http(mime=None, body=None):
            if mime:
                started.set()
                wait.wait(5)
            return 200, b"{}"

        with patch.object(expander, "ai_http", side_effect=mock_http):
            task = asyncio.create_task(self.query(self.payload))
            try:
                self.assertTrue(await asyncio.to_thread(started.wait, 2))
                self.assertEqual(await self.query(self.payload), (429, b""))
                self.assertEqual(json.loads((await self.query(b"\0"))[1])["active"], 1)
                self.assertTrue(self.worker.accepting())
                self.assertEqual(self.worker.streams, 0)
            finally:
                wait.set()
                await task
            self.assertEqual(self.worker.ai_active, 0)

    async def test_real_loopback_ping_payload_and_no_redirects(self):
        calls = []

        class FakeML(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                calls.append((self.command, self.path))
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"pong")

            def do_POST(self):
                calls.append((self.command, self.path, self.headers["Content-Type"],
                              self.rfile.read(int(self.headers["Content-Length"]))))
                self.send_response(200 if len(calls) == 2 else 302)
                self.send_header("Content-Type", "application/json")
                self.send_header("Location", "/unexpected")
                self.end_headers()
                self.wfile.write(b'{"x":1}')

        with http.server.HTTPServer(("127.0.0.1", 0), FakeML) as ml:
            thread = threading.Thread(target=ml.serve_forever, kwargs=dict(poll_interval=.02))
            thread.start()
            try:
                original = expander.http.client.HTTPConnection

                def connect(host, port, timeout):
                    self.assertEqual((host, port), ("127.0.0.1", 13003))
                    return original(host, ml.server_port, timeout=timeout)

                with patch.object(expander.http.client, "HTTPConnection", side_effect=connect):
                    self.assertTrue(json.loads((await self.query(b"\0"))[1])["ready"])
                    self.assertEqual(await self.query(self.payload), (200, b'{"x":1}'))
                    self.assertEqual(await self.query(self.payload), (502, b""))
            finally:
                ml.shutdown()
                thread.join()
        self.assertEqual(calls, [("GET", "/ping")] + [("POST", "/predict", self.mime.decode(), self.body)] * 2)
