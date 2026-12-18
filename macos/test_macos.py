import base64
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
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
        for context in (patch.object(Path, "home", return_value=self.home),
                        patch.dict(os.environ, {"LC_ALL": "en_US.UTF-8"})):
            context.start()
            self.addCleanup(context.stop)
        for field in ("CONFIG", "BIN", "STATE", "RUN"):
            self.addCleanup(setattr, mac.expander, field, getattr(mac.expander, field))
        mac.paths(self.home, "arm64")
        mac.expander.STATE.mkdir(mode=0o700)
        mac.expander.set_language([])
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
                                                           port=5050, max_jobs=1, codec="x264", language="en"))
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
                                                           port=6001,max_jobs=3,codec="x264",language="en"))
            self.assertEqual(mac.expander.key(), key)
            self.assertNotIn("VT3.",out.getvalue())

    def test_ai_opt_in_and_upgrade_preserve_pairing_both_architectures(self):
        with patch.object(mac, "install_encoder"), patch.object(mac.platform, "system", return_value="Darwin"), \
                patch.object(os, "geteuid", return_value=501), patch.object(mac.expander, "ai_crypto"), \
                patch.object(mac.expander, "ai_http", return_value=(200, b"")):
            for machine in ("arm64", "x86_64"):
                with patch.object(mac.platform, "machine", return_value=machine), \
                        patch("sys.stdout", new_callable=io.StringIO) as out:
                    mac.setup(mac.paths(self.home, machine), ["--assistant", "10.0.0.1", "--listen", "10.0.0.2"])
                    secret = mac.expander.key()
                    with patch.object(sys, "argv", ["expander_macos.py", "ai", "--tasks", "ocr",
                                                   "--max-ai", "2", "--lang", "cs"]):
                        mac.main()
                    self.assertIn("Povolené úlohy AI", out.getvalue())
                    mac.setup(mac.paths(self.home, machine), [])
                    self.assertEqual(mac.expander.ai_settings(mac.expander.settings()), ([3], 2))
                    with patch.object(sys, "argv", ["expander_macos.py", "ai", "--tasks", "off", "--lang", "en"]):
                        mac.main()
                    self.assertIn("disabled", out.getvalue())
                    self.assertEqual(mac.expander.ai_settings(mac.expander.settings()), ([], 2))
                    self.assertEqual(mac.expander.key(), secret)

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

    def test_setup_language_help_and_errors_in_both_languages(self):
        for lang, label, error in (("cs", "Místní adresa IPv4", "chyba"), ("en", "Home Assistant LAN IPv4", "error")):
            with self.subTest(lang=lang), patch.dict(os.environ, {"COLUMNS": "46"}), \
                    patch.object(sys, "argv", ["expander_macos.py", "--lang", lang, "setup", "--help"]), \
                    patch("sys.stdout", new_callable=io.StringIO) as out, self.assertRaises(SystemExit) as stopped:
                mac.main()
            self.assertEqual(stopped.exception.code, 0)
            self.assertLessEqual(max(map(len, out.getvalue().splitlines())), 46)
            self.assertIn(label, " ".join(out.getvalue().split()))
            self.assertIn("--lang", out.getvalue())
            self.assertIn(mac.VERSION, out.getvalue())
            with patch("sys.stderr", new_callable=io.StringIO) as err, self.assertRaises(SystemExit) as stopped:
                mac.setup("arm64", ["--lang=" + lang, "--assistant", "10.0.0.1", "--max-jobs", "9"])
            self.assertEqual(stopped.exception.code, 2)
            self.assertIn(error, err.getvalue())
            self.assertIn("--max-jobs", err.getvalue())
        self.assertFalse(mac.expander.CONFIG.exists())

    def test_wizard_cancelled_in_both_languages_before_writing(self):
        for lang, message in (("cs", "Instalace zrušena"), ("en", "Setup cancelled")):
            with self.subTest(lang=lang), patch("sys.stdin.isatty", return_value=True), \
                    patch("sys.stdout", new_callable=io.StringIO) as out, patch("sys.stdout.isatty", return_value=True), \
                    patch("builtins.input", return_value=""), patch.object(mac, "install_encoder") as install:
                mac.setup("arm64", ["--lang", lang])
                self.assertIn(message, out.getvalue())
                install.assert_not_called()
                self.assertFalse(mac.expander.CONFIG.exists())
                self.assertFalse((mac.expander.STATE / "pairing.key").exists())

    def test_wrong_and_incomplete_packages_explain_which_file_to_use(self):
        for machine, arch in (("x86_64", "amd64"), ("arm64", "arm64")):
            self.assertEqual(mac.paths(self.home, machine), arch)
            for lang, mismatch, bad in (("en", "mismatch", "Invalid or incomplete ZIP"),
                                        ("cs", "nesouhlasí", "Neplatný nebo neúplný ZIP")):
                with self.subTest(machine=machine, lang=lang):
                    mac.expander.set_language(["--lang", lang])
                    with self.assertRaisesRegex(ValueError, mismatch) as failure:
                        mac.install_encoder(arch, self.zip)
                    self.assertIn(f"macos-{arch}-ffmpeg-over-ip-server.zip", str(failure.exception))
                    broken = self.home / "broken.zip"
                    with zipfile.ZipFile(broken, "w") as archive:
                        archive.writestr("ffmpeg", "partial")
                    digest = hashlib.sha256(broken.read_bytes()).hexdigest()
                    with patch.dict(mac.SHA256, {arch: digest}), self.assertRaisesRegex(ValueError, bad):
                        mac.install_encoder(arch, broken)
                    self.assertFalse(mac.expander.BIN.exists())
                    self.assertFalse(mac.expander.CONFIG.exists())

    def test_architecture_and_network_errors_are_localized(self):
        for lang, unsupported, failed in (("cs", "Nepodporovaná", "Stažení"), ("en", "Unsupported", "Download failed")):
            mac.expander.set_language(["--lang", lang])
            with self.assertRaisesRegex(ValueError, unsupported):
                mac.paths(self.home, "powerpc")
            with patch.object(mac.urllib.request, "urlopen", side_effect=OSError("private")), \
                    self.assertRaisesRegex(RuntimeError, failed) as err, patch("sys.stdout", io.StringIO()):
                mac.install_encoder("arm64", None)
            self.assertNotIn("private", str(err.exception))
            self.assertIn("--archive", str(err.exception))
            self.assertFalse(mac.expander.BIN.exists())

    def test_clean_and_migrated_profile_keep_language_across_processes(self):
        # Substitute only the OS identity and encoder install. Exercise the real CLI and private files.
        script = """import os, platform, sys
import expander_macos as mac
platform.system = lambda: 'Darwin'
platform.machine = lambda: os.environ['TEST_ARCH']
os.geteuid = lambda: 501
mac.install_encoder = lambda *a: None
mac.main()
"""
        def run(*args):
            return subprocess.run([sys.executable, "-B", "-c", script, *args], cwd=Path(mac.__file__).parent,
                                  env=dict(os.environ, HOME=str(self.home), TEST_ARCH=machine, LC_ALL="C", PYTHONUTF8="1"),
                                  check=True, capture_output=True, encoding="utf-8").stdout

        config = mac.expander.CONFIG
        args = ["--assistant", "10.0.0.1", "--listen", "10.0.0.2", "--max-jobs", "3"]
        for machine, legacy in (("arm64", False), ("x86_64", True)):
            with self.subTest(machine=machine, legacy=legacy):
                if legacy:
                    old = dict(assistant="10.0.0.1", listen="10.0.0.2", port=6001, max_jobs=3, codec="x264",
                               custom="unchanged")
                    mac.expander.replace(config, json.dumps(old).encode())
                    prior = mac.expander.key()
                self.assertIn("připraven", run("setup", "--lang", "cs", *args))
                key = mac.expander.key(create=False)
                if legacy:
                    self.assertEqual(key, prior)
                    self.assertEqual(mac.expander.settings(), dict(old, language="cs"))
                self.assertIn("dočasné složce", run("help"))
                self.assertIn("temporary directory", run("--lang", "en", "help"))
                self.assertIn("temporary directory", run("help"))
                self.assertIn("dočasné složce", run("help", "--lang=cs"))
                self.assertIn("dočasné složce", run("help"))
                self.assertEqual(mac.expander.settings()["language"], "cs")
                self.assertEqual(mac.expander.key(create=False), key)
                self.assertTrue(run("pair").startswith("VT3."))

    def test_environment_and_saved_preference_do_not_modify_machine_status(self):
        with patch.dict(os.environ, {"LC_ALL": "cs_CZ.UTF-8"}), patch.object(mac, "install_encoder"), \
                patch("sys.stdout", io.StringIO()):
            mac.setup("arm64", ["--assistant", "10.0.0.1", "--listen", "10.0.0.2"])
        self.assertEqual(mac.expander.settings()["language"], "cs")
        status = {"timestamp": 123.0, "activity": {"videos": [{"name": "Červen.mp4"}]}}
        (mac.expander.RUN / "status.json").write_text(json.dumps(status))
        for lang in ("en", "cs"):
            with patch.object(sys, "argv", ["expander_macos.py", "status", "--json", "--lang", lang]), \
                    patch.object(mac.expander.time, "time", return_value=123.0), patch("sys.stdout", io.StringIO()) as out:
                mac.expander.main(mac=True)
            self.assertEqual(out.getvalue(), json.dumps(status) + "\n")
            self.assertEqual(mac.expander.settings()["language"], lang)


if __name__ == "__main__":
    unittest.main()
