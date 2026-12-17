import asyncio
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import expander
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests" / "reference"))
import monitor


class SetupGuide(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for context in (patch.dict(os.environ, {"LC_ALL": "C"}),
                        patch.object(expander, "CONFIG", self.root / "config.json"),
                        patch.object(expander, "STATE", self.root), patch.object(expander, "RUN", self.root)):
            context.start()
            self.addCleanup(context.stop)
        expander.set_language([])
        self.addCleanup(expander.set_language, [])

    def run_cli(self, *args):
        with patch.object(sys, "argv", ["immich-expander", *args]), patch("sys.stdout", new_callable=io.StringIO) as stdout:
            expander.main()
            return stdout.getvalue()

    def test_environment_help_and_czech_confirmation_before_setup(self):
        with patch.dict(os.environ, {"LC_ALL": "", "LC_MESSAGES": "cs_CZ.UTF-8", "LANG": "en_US"}):
            self.assertIn("Řešení problémů", self.run_cli("help"))
            self.assertIn("Troubleshooting", self.run_cli("--lang=en", "guide"))
            self.assertIn("Pravidla kódování", self.run_cli("guide", "--lang", "cs"))
            self.assertFalse(expander.CONFIG.exists())
            with patch("sys.stdin.isatty", return_value=True), patch("sys.stdout.isatty", return_value=True), \
                    patch("builtins.input", side_effect=["invalid", "10.0.0.10", "ano", "10.0.0.10", "ne"]), \
                    patch("sys.stdout", new_callable=io.StringIO) as out:
                out.isatty = lambda: True
                self.assertEqual(expander.first_run(), "10.0.0.10")
                self.assertIsNone(expander.first_run())
                self.assertIn("Zadej jen soukromou", out.getvalue())

    @patch("time.time", return_value=1700000000)
    def test_language_round_trip_preserves_pairing_status_and_permissions(self, _now):
        cfg = dict(codec="x264", assistant="10.0.0.10", listen="10.0.0.20", port=5050, max_jobs=3,
                   custom={"name": "Dlouhý název počítače"})
        expander.CONFIG.write_text(json.dumps(cfg))
        expander.CONFIG.chmod(0o640)
        expander.key()
        original = self.run_cli("pair")
        filename = "Rodina Červen " * 8 + ".mp4"
        status = dict(timestamp=time.time(), connected=True, ready=True, jobs=1, max_jobs=3, streams=1,
                      paused=False, remote_paused=False, rx=1536, tx=512, codec="x264",
                      activity={"videos": [{"name": filename, "id": "0"*32, "elapsed": 125, "eta": 19}],
                                "averages": [{"minutes": 5, "per_min": 1.2, "realtime": 2.5}],
                                "history": [{"result": "Done", "name": filename, "elapsed": 76}]})
        (self.root/"status.json").write_text(json.dumps(status))
        for lang, marker, number, result in (("cs", "Příjem", "1,5 KiB/s", "Dokončeno"),
                                              ("en", "Receive", "1.5 KiB/s", "Done"),
                                              ("cs", "Příjem", "1,5 KiB/s", "Dokončeno")):
            text = self.run_cli("status", "--lang", lang)
            self.assertIn(marker, text)
            self.assertIn(number, text)
            self.assertIn(result, text)
            self.assertIn(filename, text)
            # Each invocation reads the profile again, independent of the previous process.
            with patch.dict(os.environ, {"LC_ALL": "cs_CZ" if lang == "en" else "en_US"}):
                self.assertEqual(self.run_cli("status"), text)
                self.assertEqual(self.run_cli("pair"), original)
                self.assertEqual(self.run_cli("status", "--json"), json.dumps(status) + "\n")
                self.assertEqual(expander.settings(), dict(cfg, language=lang))
                self.assertEqual(expander.CONFIG.stat().st_mode & 0o777, 0o640)

    def test_help_errors_and_offline_state_use_saved_language(self):
        cfg = dict(codec="x264", assistant="10.0.0.10", listen="10.0.0.20", port=5050, language="cs")
        expander.CONFIG.write_text(json.dumps(cfg))
        with self.assertRaisesRegex(RuntimeError, "Stav kodéru"):
            self.run_cli("status")
        self.assertIn("pozastavený", self.run_cli("pause"))
        self.assertIn("zrušena", self.run_cli("resume"))
        with patch("sys.stderr", new_callable=io.StringIO) as out, self.assertRaises(SystemExit):
            self.run_cli("--lang", "xx")
        self.assertIn("Použij --lang cs", out.getvalue())
        self.assertEqual(expander.settings(), cfg)
        with patch("sys.stderr", new_callable=io.StringIO) as out, patch.object(expander, "replace", side_effect=PermissionError()):
            self.assertIn("Troubleshooting", self.run_cli("help", "--lang", "en"))
            self.assertIn("this session only", out.getvalue())
        self.assertEqual(expander.settings(), cfg)
        with patch("sys.stdout", new_callable=io.StringIO) as out, \
                patch.object(sys, "argv", ["immich-expander", "--help"]), self.assertRaises(SystemExit):
            expander.main()
        self.assertIn("použití:", out.getvalue())
        self.assertIn("formátu JSON", out.getvalue())

    def test_empty_status_and_os_errors_are_localized(self):
        idle = dict(codec="x264", connected=False, ready=False, jobs=0, streams=0, paused=False,
                    remote_paused=False, rx=0, tx=0, activity={})
        for lang, idle_text, error_text in (("cs", "žádné aktivní", "Přístup"), ("en", "No active", "Access")):
            expander.set_language(["--lang", lang])
            with patch("sys.stdout", new_callable=io.StringIO) as out:
                expander.print_status(idle)
            self.assertIn(idle_text, out.getvalue())
            error = expander.friendly_error(PermissionError("private filename"))
            self.assertIn(error_text, error)
            self.assertNotIn("private filename", error)

    def test_help_before_setup_never_reads_secrets(self):
        for arg in ([], ["help"], ["guide"]):
            with patch.object(sys, "argv", ["immich-expander", *arg]), patch.object(expander, "settings") as cfg, \
                    patch.object(expander, "key") as key, patch("sys.stdout", new_callable=io.StringIO) as out:
                expander.main()
                cfg.assert_not_called()
                key.assert_not_called()
                self.assertIn("Troubleshooting", out.getvalue())
                self.assertIn("Encoding rules", out.getvalue())
                self.assertNotIn("VT3.", out.getvalue())

    def test_redirected_input_cannot_run_setup(self):
        with patch("sys.stdin", io.StringIO("10.0.0.10\ny\n")), patch("sys.stdout", io.StringIO()), \
                patch("builtins.input") as ask:
            self.assertIsNone(expander.first_run())
            ask.assert_not_called()

    def test_interactive_confirmation_is_opt_in(self):
        with patch("sys.stdin.isatty", return_value=True), patch("sys.stdout.isatty", return_value=True), \
                patch.object(expander, "guide"), patch("builtins.print"), \
                patch("builtins.input", side_effect=["10.0.0.10", "", "invalid", "10.0.0.10", "y"]):
            self.assertIsNone(expander.first_run())
            self.assertEqual(expander.first_run(), "10.0.0.10")

    def test_pair_never_creates_a_new_identity_or_prints_unprotected_data(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(expander, "STATE", Path(tmp)), \
                patch.object(sys, "argv", ["immich-expander", "pair"]), patch.object(expander, "settings", return_value={}), \
                patch("sys.stdout", new_callable=io.StringIO) as out:
            path = Path(tmp)/"pairing.key"
            with self.assertRaisesRegex(RuntimeError, "missing"):
                expander.main()
            self.assertFalse(path.exists())
            expander.key()
            path.chmod(0o644)
            with self.assertRaisesRegex(RuntimeError, "private"):
                expander.main()
            path.unlink()
            path.symlink_to(Path(tmp)/"other")
            with self.assertRaises(OSError):
                expander.main()
            self.assertEqual(out.getvalue(), "")

    def test_invalid_settings_and_missing_status_give_recovery_steps(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(expander, "RUN", Path(tmp)), \
                patch.object(expander, "CONFIG", Path(tmp)/"settings"), patch.object(sys, "argv", ["immich-expander", "status"]):
            with self.assertRaisesRegex(RuntimeError, "help"):
                expander.main()
            cfg = dict(codec="x264", assistant="10.0.0.10", listen="10.0.0.20", port=5050)
            for change in ({"port": 5050.5}, {"listen": cfg["assistant"]}, {"assistant": 167772161}):
                expander.CONFIG.write_text(json.dumps({**cfg, **change}))
                with self.assertRaises(ValueError):
                    expander.main()
            expander.CONFIG.write_text(json.dumps(cfg))
            with self.assertRaisesRegex(RuntimeError, "systemctl"):
                expander.main()
            with self.assertRaisesRegex(RuntimeError, "another Terminal"):
                expander.main(mac=True)


class Client(unittest.IsolatedAsyncioTestCase):
    async def test_authenticated_monitor_pause_resume_and_occupied_encoder(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(expander, "STATE", Path(tmp)), patch.object(expander, "RUN", Path(tmp)):
            worker = expander.Worker({"assistant":"127.0.0.1"}, b"test credential")
            worker.up = True
            server = await asyncio.start_server(worker.connection, "127.0.0.1", 0)
            async with server:
                address = "127.0.0.1:" + str(server.sockets[0].getsockname()[1])
                peer = {"address":address, "secret":"test credential"}
                async def poll(pause):
                    return await asyncio.to_thread(monitor.poll,peer,{"protocol":2,"drain":pause})
                result = await poll(True)
                self.assertTrue(result["remoteDrain"])
                self.assertFalse(worker.accepting())
                self.assertTrue((Path(tmp)/"remote-paused").exists())
                forged = await asyncio.to_thread(monitor.poll,dict(peer,secret="wrong"),{"protocol":2,"drain":False})
                self.assertEqual(forged["state"],"unverified")
                self.assertFalse(worker.accepting())
                await poll(False)
                self.assertTrue(worker.accepting())
                worker.streams = 1
                self.assertFalse(worker.accepting())
                self.assertEqual((await poll(True))["streams"],1)
                await asyncio.to_thread(monitor.poll,peer,{"protocol":2,"drain":False,"maxJobs":3})
                self.assertTrue(worker.accepting())
                worker.cfg["max_jobs"]=2
                worker.streams=2
                self.assertFalse(worker.accepting())
                worker.streams=1
                job="0123456789abcdef"*2
                (Path(tmp)/"skip").write_bytes(bytes.fromhex(job))
                view={"protocol":2,"skipProtocol":1,"drain":False,"videos":[{"id":job,"canSkip":True}]}
                self.assertEqual((await asyncio.to_thread(monitor.poll,peer,view))["skipJob"],job)
                self.assertNotIn("skipJob",await asyncio.to_thread(monitor.poll,peer,dict(view,videos=[])))
                self.assertNotIn("skipJob",await asyncio.to_thread(monitor.poll,peer,dict(view,skipProtocol=0)))


if __name__ == "__main__":
    unittest.main()
