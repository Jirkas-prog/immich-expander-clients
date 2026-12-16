import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

import install


class Installation(unittest.TestCase):
    def test_offline_guide_does_not_require_root_or_systemd(self):
        with patch.object(sys, "argv", ["install.py", "--guide"]), patch.object(install, "guide") as guide, \
                patch.object(install, "select_encoder") as select, self.assertRaises(SystemExit) as result:
            install.install()
        self.assertEqual(result.exception.code, 0)
        guide.assert_called_once()
        select.assert_not_called()

    def test_first_run_prompts_only_without_scripted_arguments(self):
        with patch.object(install, "CONFIG") as cfg, patch.object(install.os, "geteuid", return_value=0), \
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
