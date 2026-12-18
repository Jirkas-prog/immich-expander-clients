import io
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import expander
import install


class Installation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for context in (patch.dict(os.environ, {"LC_ALL": "C"}),
                        patch.object(install, "CONFIG", self.root / "settings.json"),
                        patch.object(install, "ROOT", self.root / "opt"),
                        patch.object(install, "RUN", self.root),
                        patch.object(install, "SYSTEMD", self.root),
                        patch.object(install, "UNIT", self.root / "unit"),
                        patch.object(install, "CLI", self.root / "cli"),
                        patch.object(install.platform, "machine", return_value="x86_64"),
                        patch.object(install.shutil, "which", return_value="systemd-run"),
                        patch.object(sys, "platform", "linux")):
            context.start()
            self.addCleanup(context.stop)
        expander.set_language([], install.CONFIG)

    def test_localized_help_and_errors_without_installation(self):
        for lang, heading, guide_text, error in (("cs", "použití:", "Řešení problémů", "Chybí nebo"),
                                                 ("en", "usage:", "Troubleshooting", "Missing or")):
            for flag, text in (("--help", heading), ("--guide", guide_text), ("--codec=wrong", error)):
                with patch.object(sys, "argv", ["install.py", flag, "--lang", lang]), \
                        patch.object(os, "geteuid", create=True) as uid, \
                        patch("sys.stdout", new_callable=io.StringIO) as out, \
                        patch("sys.stderr", new_callable=io.StringIO) as err, self.assertRaises(SystemExit) as result:
                    install.install()
                self.assertEqual(result.exception.code, 2 if flag.startswith("--codec") else 0)
                self.assertIn(text, out.getvalue() + err.getvalue())
                uid.assert_not_called()
        self.assertFalse(install.CONFIG.exists())

    def test_cancelled_setup_and_bad_archive_leave_settings_untouched(self):
        for lang, cancelled, mismatch in (("cs", "zrušena", "Kontrolní součet"), ("en", "cancelled", "mismatch")):
            with patch.object(sys, "argv", ["install.py", "--lang", lang]), \
                    patch.object(os, "geteuid", return_value=0, create=True), \
                    patch("sys.stdin.isatty", return_value=True), patch("sys.stdout.isatty", return_value=True), \
                    patch("builtins.input", return_value=""), patch("builtins.print"), \
                    patch("sys.stderr", new_callable=io.StringIO) as err, self.assertRaises(SystemExit) as result:
                install.install()
            self.assertEqual(result.exception.code, 0)
            self.assertIn(cancelled, err.getvalue())
            archive = self.root / "invalid.zip"
            archive.write_bytes(b"wrong architecture")
            args = ["install.py", "--lang", lang, "--assistant", "10.0.0.10", "--listen", "10.0.0.20",
                    "--archive", str(archive)]
            with patch.object(sys, "argv", args), patch.object(os, "geteuid", return_value=0, create=True), \
                    patch.object(install.urllib.request, "urlopen") as download, self.assertRaisesRegex(ValueError, mismatch):
                install.install()
            download.assert_not_called()
            self.assertFalse(install.CONFIG.exists())
            self.assertFalse(install.CLI.exists())

    def test_clean_install_and_upgrade_in_isolated_directories(self):
        (install.ROOT / "encoder-7.0.0-amd64").mkdir(parents=True)
        status = install.RUN / "status.json"

        def fake_systemctl(args, **kwargs):
            self.assertEqual(args[0], "systemctl")
            if args[1] == "restart":
                status.write_text(json.dumps(dict(timestamp=time.time(), codec="x264", jobs=0, streams=0)))

        fresh = ["--assistant", "10.0.0.10", "--listen", "10.0.0.20", "--port", "5100", "--max-jobs", "3"]
        for options, lang, message in ((fresh, "cs", "Kodér je připraven"),
                                       (["--lang=en"], "en", "Encoder ready"),
                                       ([], "en", "Encoder ready"),
                                       (["--lang", "cs"], "cs", "Kodér je připraven")):
            with patch.object(sys, "argv", ["install.py", *options]), patch.dict(os.environ, {"LC_ALL": "cs_CZ.UTF-8"}), \
                    patch.object(os, "geteuid", return_value=0, create=True), \
                    patch.object(install, "select_encoder", return_value=("x264", [])), \
                    patch.object(subprocess, "run", side_effect=fake_systemctl), \
                    patch.object(install.urllib.request, "urlopen") as download, \
                    patch("sys.stdout", new_callable=io.StringIO) as out:
                install.install()
            download.assert_not_called()
            self.assertIn(message, out.getvalue())
            self.assertIn("10.0.0.20:5100", out.getvalue())
            cfg = json.loads(install.CONFIG.read_text())
            self.assertEqual((cfg["language"], cfg["max_jobs"], cfg["codec"]), (lang, 3, "x264"))
            self.assertEqual(install.CLI.read_bytes(), (install.SOURCE / "expander.py").read_text(encoding="utf-8").encode())
            self.assertTrue(install.CLI.read_bytes().startswith(b"#!/usr/bin/env python3\n"))
            self.assertIn("DevicePolicy=closed", install.UNIT.read_text())
            self.assertEqual(install.CONFIG.stat().st_mode & 0o777, 0o644)
            self.assertEqual(install.CLI.stat().st_mode & 0o777, 0o755)
            if options is fresh:
                del cfg["language"]  # Simulate the previous version's installed profile.
                cfg["custom"] = "Dlouhý název"
                cfg.update(ai_tasks=["clip", "ocr"], max_ai=2)
                install.CONFIG.write_text(json.dumps(cfg))
            else:
                self.assertEqual(cfg["custom"], "Dlouhý název")
                self.assertEqual((cfg["ai_tasks"], cfg["max_ai"]), (["clip", "ocr"], 2))

    def test_updating_while_ai_is_active_leaves_running_installation_untouched(self):
        (install.ROOT / "encoder-7.0.0-amd64").mkdir(parents=True)
        (install.RUN / "status.json").write_text(json.dumps(dict(timestamp=time.time(), jobs=0, streams=0,
                                                                ai={"active": 1})))
        with patch.object(sys, "argv", ["install.py", "--assistant", "10.0.0.1", "--listen", "10.0.0.2"]), \
                patch.object(os, "geteuid", return_value=0, create=True), \
                patch.object(install, "select_encoder", return_value=("x264", [])), \
                patch.object(subprocess, "run") as process, patch("sys.stdout", new_callable=io.StringIO):
            with self.assertRaises(RuntimeError):
                install.install()
        process.assert_not_called()
        self.assertFalse(install.CLI.exists())

    def test_offline_guide_does_not_require_root_or_systemd(self):
        with patch.object(sys, "argv", ["install.py", "--guide"]), patch.object(install, "guide") as guide, \
                patch.object(install, "select_encoder") as select, self.assertRaises(SystemExit) as result:
            install.install()
        self.assertEqual(result.exception.code, 0)
        guide.assert_called_once()
        select.assert_not_called()

    def test_first_run_prompts_only_without_scripted_arguments(self):
        with patch.object(install, "CONFIG") as cfg, patch.object(install.os, "geteuid", return_value=0, create=True), \
                patch.object(Path, "is_dir", return_value=True), patch.object(install, "local_address", return_value="10.0.0.20"), \
                patch.object(install, "first_run", return_value="10.0.0.10") as ask:
            cfg.is_file.return_value=False
            with patch.object(sys, "argv", ["install.py"]):
                self.assertEqual(install.arguments().assistant, "10.0.0.10")
            with patch.object(sys, "argv", ["install.py", "--assistant", "10.0.0.11"]):
                self.assertEqual(install.arguments().assistant, "10.0.0.11")
            ask.assert_called_once()
            cfg.is_file.return_value=True
            cfg.read_text.return_value='{"assistant":"10.0.0.9","listen":"10.0.0.7","port":5321,"max_jobs":3}'
            with patch.object(sys, "argv", ["install.py"]):
                args=install.arguments()
                self.assertEqual((args.listen,args.port,args.max_jobs),("10.0.0.7",5321,3))
            ask.assert_called_once()

    def test_only_verified_architectures(self):
        for machine, arch in (("x86_64", "amd64"), ("AMD64", "amd64"), ("aarch64", "arm64"), ("arm64", "arm64")):
            self.assertEqual(install.architecture(machine), arch)
            self.assertIn(arch, install.HASHES)
        with self.assertRaisesRegex(ValueError, "No official"):
            install.architecture("armv7l")

    def test_headless_cpu_requires_no_gpu_or_render_group(self):
        with patch.object(install, "probe") as probe:
            self.assertEqual(install.select_encoder("x264", Path("/encoder")), ("x264", []))
            self.assertNotIn("SupplementaryGroups", " ".join(probe.call_args.kwargs["prefix"]))

    def test_auto_falls_back_after_device_and_driver_failure(self):
        with patch.object(install, "device_access", side_effect=[ValueError(), ["DeviceAllow=/dev/dri/renderD128 rw"], []]), \
                patch.object(install, "probe", side_effect=[subprocess.CalledProcessError(1, "ffmpeg"), None]) as probe:
            self.assertEqual(install.select_encoder("auto", Path("/encoder")), ("x264", []))
            self.assertEqual([call.args[0] for call in probe.call_args_list], ["vaapi", "x264"])

    def test_explicit_hardware_is_not_silently_replaced(self):
        with patch.object(install, "device_access", side_effect=ValueError("missing")):
            with self.assertRaisesRegex(RuntimeError, "nvenc"):
                install.select_encoder("nvenc", Path("/encoder"))

    def test_route_discovery_uses_selected_interface(self):
        with patch.object(install.socket, "socket") as socket:
            route = socket.return_value.__enter__.return_value
            route.getsockname.return_value = ("10.0.0.50", 12000)
            self.assertEqual(install.local_address("10.0.0.5"), "10.0.0.50")
            route.connect.assert_called_once_with(("10.0.0.5", 8123))
            route.send.assert_not_called()


if __name__ == "__main__":
    unittest.main()
