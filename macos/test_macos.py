import base64
import hashlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import expander_macos as mac


class MacSetup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/tmp" if sys.platform == "darwin" else None)
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        for field in ("CONFIG", "BIN", "STATE", "RUN"):
            self.addCleanup(setattr, mac.expander, field, getattr(mac.expander, field))
        mac.paths(self.home, "arm64")
        mac.expander.STATE.mkdir()
        self.zip = self.home / "sample.zip"
        with zipfile.ZipFile(self.zip, "w") as archive:
            for name in mac.FILES:
                archive.writestr(name, "test")
            archive.writestr("../escape", "ignored")
        self.digest = hashlib.sha256(self.zip.read_bytes()).hexdigest()

    def test_platform(self):
        self.assertEqual(mac.paths(self.home, "x86_64"), "amd64")
        self.assertEqual(mac.paths(self.home, "arm64"), "arm64")
        with self.assertRaises(ValueError):
            mac.paths(self.home, "powerpc")

    def test_setup_and_pair(self):
        with patch.dict(mac.SHA256, arm64=self.digest), patch.object(mac.expander, "probe") as probe, \
                patch.object(mac, "local_address", return_value="192.168.1.25"), patch("sys.stdout", new_callable=io.StringIO) as out:
            args = ["--assistant", "192.168.1.10", "--archive", str(self.zip)]
            mac.setup("arm64", args)
            self.assertEqual(mac.expander.settings(), dict(assistant="192.168.1.10", listen="192.168.1.25",
                                                           port=5050, max_jobs=1, codec="x264"))
            self.assertEqual({f.name for f in mac.expander.BIN.iterdir()}, set(mac.FILES))
            self.assertFalse((mac.expander.STATE / "escape").exists())
            key = mac.expander.key()
            mac.setup("arm64", args + ["--max-jobs", "3"])
            self.assertEqual(mac.expander.settings()["max_jobs"], 3)
            self.assertEqual(probe.call_count, 2)
            with patch.object(sys, "argv", ["expander_macos.py", "pair"]):
                mac.expander.main()
            token = out.getvalue().splitlines()[-1]
            self.assertTrue(token.startswith("VT3."))
            self.assertEqual(base64.b64decode(token[4:]), b"192.168.1.25:5050|" + key + b"|x264")

    def test_setup_keeps_port_interface_limit_and_key(self):
        with patch.object(mac, "install_encoder"), patch.object(mac, "local_address") as route, \
                patch("sys.stdout", new_callable=io.StringIO) as out:
            mac.setup("arm64", ["--assistant","10.0.0.1","--listen","10.0.0.2","--port","6001","--max-jobs","3"])
            key=mac.expander.key()
            mac.setup("arm64", ["--assistant","10.0.0.1"])
            route.assert_not_called()
            self.assertEqual(mac.expander.settings(), dict(assistant="10.0.0.1",listen="10.0.0.2",
                                                           port=6001,max_jobs=3,codec="x264"))
            self.assertEqual(mac.expander.key(), key)
            self.assertNotIn("VT3.",out.getvalue())

    def test_help_and_redirected_first_run_have_no_side_effects(self):
        for args in ([], ["--help"], ["help"], ["guide"]):
            with patch.object(sys,"argv",["expander_macos.py",*args]), patch("sys.stdin",io.StringIO()), \
                    patch("sys.stdout",new_callable=io.StringIO) as out, patch.object(mac,"install_encoder") as install:
                mac.main()
                self.assertIn("Troubleshooting",out.getvalue())
                self.assertIn("python3 expander_macos.py serve",out.getvalue())
                self.assertNotIn("sudo",out.getvalue())
                install.assert_not_called()
                self.assertFalse(mac.expander.CONFIG.exists())

    def test_first_run_cancel_stops_before_install(self):
        with patch.object(mac.expander, "first_run",return_value=None), patch("sys.stdin.isatty",return_value=True), \
                patch("sys.stdout.isatty",return_value=True),patch("builtins.print"), patch.object(mac,"install_encoder") as install:
            mac.setup("arm64",[])
            install.assert_not_called()
            self.assertFalse(mac.expander.CONFIG.exists())

    def test_download_and_probe(self):
        with patch.dict(mac.SHA256, arm64=self.digest), patch.object(mac.urllib.request, "urlopen",
                return_value=io.BytesIO(self.zip.read_bytes())) as url, patch.object(mac.subprocess, "run") as run:
            mac.install_encoder("arm64", None)
            self.assertIn("macos-arm64-ffmpeg-over-ip-server.zip", url.call_args.args[0])
            self.assertIn("libx264", run.call_args.args[0])
            self.assertFalse(mac.expander.CONFIG.exists())
            self.assertFalse((mac.expander.STATE / "pairing.key").exists())
            mac.expander.probe("x264")
            self.assertEqual(run.call_args.args[0][0], mac.expander.BIN / "ffmpeg")

    def test_bad_digest_or_failed_probe_leaves_no_install(self):
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            mac.install_encoder("arm64", self.zip)
        with patch.dict(mac.SHA256, arm64=self.digest), patch.object(mac.expander, "probe", side_effect=RuntimeError), \
                self.assertRaises(RuntimeError):
            mac.install_encoder("arm64", self.zip)
        self.assertFalse(mac.expander.BIN.exists())
        self.assertFalse(mac.expander.CONFIG.exists())

    def test_invalid_addresses_and_limits(self):
        for args in (["--assistant", "8.8.8.8"], ["--assistant", "192.168.1.2", "--max-jobs", "9"],
                     ["--assistant", "192.168.1.2", "--listen", "192.168.1.2"]):
            with self.assertRaises(SystemExit), patch("sys.stderr", io.StringIO()):
                mac.setup("arm64", args)


if __name__ == "__main__":
    unittest.main()
