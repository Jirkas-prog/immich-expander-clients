import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

import install


class Installation(unittest.TestCase):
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
