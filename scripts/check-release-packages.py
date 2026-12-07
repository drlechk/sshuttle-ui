"""Exercise the release planner with the asset names GitHub stores."""

import json
import os
from pathlib import Path
import subprocess
import sys
import unittest


TAG = "v2.0.1-beta.1"
STANDARD = [f"sshuttle.UI_{TAG[1:]}_{suffix}" for suffix in (
    "universal.dmg", "x64-setup.exe", "amd64.deb", "amd64.AppImage",
    "arm64.deb", "aarch64.AppImage",
)] + [f"sshuttle.UI-{TAG[1:]}-1.{arch}.rpm" for arch in ("x86_64", "aarch64")]
OC = [f"OpenConnect-Shuttle-UI_{TAG[1:]}_{suffix}" for suffix in (
    "macOS-universal.dmg", "Windows-x64-setup.exe",
    "Linux-x64.deb", "Linux-x64.rpm", "Linux-x64.AppImage",
    "Linux-ARM64.deb", "Linux-ARM64.rpm", "Linux-ARM64.AppImage",
)]


def release(names):
    return {"tagName": TAG, "assets": [
        {"name": name, "state": "uploaded", "size": 123} for name in names
    ]}


def planner(data, *flags, check=True):
    return subprocess.run(
        [sys.executable, Path(__file__).with_name("release-packages.py"), TAG, *flags],
        input=json.dumps(data), text=True, capture_output=True, check=check,
        env={**os.environ, "GH_REPO": "test/shuttle", "GITHUB_SERVER_URL": "https://github.com"},
    )


class ReleasePackagesTest(unittest.TestCase):
    def test_build_both_editions_from_scratch(self):
        jobs = json.loads(planner(release([])).stdout)["include"]
        self.assertEqual(len(jobs), 8)
        for job in jobs:
            if job["edition"] == "standard":
                self.assertEqual(job["pattern"], "")
            else:
                self.assertEqual(job["edition"], "openconnect")
                self.assertTrue(any(job["pattern"].replace("[ext]", Path(name).suffix) == name for name in OC))
        pending = json.loads(planner(release(STANDARD)).stdout)["include"]
        self.assertEqual([job["edition"] for job in pending], ["openconnect"] * 4)

    def test_incomplete_upload(self):
        data = release(STANDARD + OC)
        for asset in data["assets"]:
            if asset["name"] == OC[-2]:
                asset["size"] = 0
            if asset["name"] == OC[-1]:
                asset["state"] = "new"
        jobs = json.loads(planner(data).stdout)["include"]
        self.assertEqual(len(jobs), 1)
        self.assertEqual((jobs[0]["platform"], jobs[0]["edition"], jobs[0]["args"]),
                         ("ubuntu-22.04-arm", "openconnect", "--bundles rpm,appimage"))
        for flag in ("--verify", "--notes"):
            self.assertNotEqual(planner(data, flag, check=False).returncode, 0)

    def test_complete_release_and_notes(self):
        data = release(STANDARD + OC)
        self.assertEqual(json.loads(planner(data).stdout)["include"], [])
        planner(data, "--verify")
        original = "## Changes\n\n- Added profiles.\n"
        data["body"] = original
        notes = planner(data, "--notes").stdout
        self.assertTrue(notes.endswith(original))
        self.assertIn("| Standard · SSH | OpenConnect · VPN + SSH |", notes)
        for name in STANDARD + OC:
            self.assertEqual(notes.count(f"https://github.com/test/shuttle/releases/download/{TAG}/{name})"), 1)
        data["body"] = notes
        self.assertEqual(planner(data, "--notes").stdout, notes)

    def test_legacy_and_tag_guard(self):
        data = release(STANDARD)
        planner(data, "--legacy", "--verify")
        self.assertNotEqual(planner(data, "--verify", check=False).returncode, 0)
        data["tagName"] = "v2.0.0"
        self.assertNotEqual(planner(data, "--legacy", "--verify", check=False).returncode, 0)


if __name__ == "__main__":
    unittest.main()
