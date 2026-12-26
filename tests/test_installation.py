"""Installation planning and existing settings must work without the GUI."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from tools.configure_install import configure

ROOT = Path(__file__).resolve().parents[1]


class SetupTests(unittest.TestCase):
    def test_setup_profiles(self):
        for profile in ("original", "online", "local"):
            with self.subTest(profile=profile):
                result = subprocess.run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                                         "-File", ROOT / "tools/setup.ps1", "-Profile", profile,
                                         "-Device", "cpu", "-PlanOnly"], check=True, capture_output=True)
                plan = json.loads(result.stdout)
                self.assertEqual(plan["device"], "cpu")
                self.assertEqual(plan["profile"], profile)
                self.assertEqual(plan["assets"], ["asr", "align"] +
                                 (["translate", "runtime"] if profile == "local" else []))
                self.assertTrue(plan["torch_index"].endswith("/cpu"))
                self.assertEqual(plan["torch_packages"], ["torch==2.8.0+cpu", "torchaudio==2.8.0+cpu"])

    def test_configure_preserves_settings(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "settings.json"
            configure(path, "online", "cpu")
            self.assertEqual(json.loads(path.read_text())["translation_backend"], "online")
            original = {"online_translation_secret": "mock", "translation_backend": "local"}
            path.write_text(json.dumps(original), encoding="utf-8")
            configure(path, "online", "cuda")
            self.assertEqual(json.loads(path.read_text()), dict(original, installation_device="cuda",
                                                                installation_profile="online"))
            path.write_text("{broken", encoding="utf-8")
            with self.assertRaises(ValueError):
                configure(path, "original", "cpu")
            self.assertEqual(path.read_text(), "{broken")
