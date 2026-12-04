"""List native builds whose versioned installers are missing from a GitHub Release."""
import json
import re
import sys

tag = sys.argv[1]
if not re.fullmatch(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", tag):
    raise SystemExit(f"Invalid release tag {tag!r}")
version = tag[1:]
release = json.load(sys.stdin)
if release["tagName"] != tag:
    raise SystemExit("Release tag mismatch")
assets = {a["name"] for a in release["assets"] if a["state"] == "uploaded" and a["size"] > 0}
prefix = f"sshuttle.UI_{version}_"
targets = [
    ("macos-15-intel", "--target universal-apple-darwin --bundles dmg",
     [prefix + "universal.dmg"]),
    ("windows-latest", "--target x86_64-pc-windows-msvc --bundles nsis",
     [prefix + "x64-setup.exe"]),
]
for runner, deb_arch, rpm_arch, appimage_arch in [
    ("ubuntu-22.04", "amd64", "x86_64", "amd64"),
    ("ubuntu-22.04-arm", "arm64", "aarch64", "aarch64"),
]:
    targets.append((runner, "--bundles deb,rpm,appimage", [
        prefix + deb_arch + ".deb", f"sshuttle.UI-{version}-1.{rpm_arch}.rpm",
        prefix + appimage_arch + ".AppImage",
    ]))

include = []
for runner, args, names in targets:
    missing = [name for name in names if name not in assets]
    if missing:
        print(f"{runner} needs {', '.join(missing)}", file=sys.stderr)
        include.append({"platform": runner, "args": args})
if "--verify" in sys.argv and include:
    raise SystemExit("Release is incomplete")
print(json.dumps({"include": include}, separators=(",", ":")))
