import asyncio
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import expander
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests" / "reference"))
import monitor


class SetupGuide(unittest.TestCase):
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
