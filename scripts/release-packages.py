"""Plan, verify and describe the installers belonging to a single release tag."""
import argparse
import json
import os
import re
import sys

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("tag")
parser.add_argument("--legacy", action="store_true", help="Tag predates dual-edition builds")
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--verify", action="store_true")
mode.add_argument("--notes", action="store_true")
args = parser.parse_args()
if not re.fullmatch(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", args.tag):
    raise SystemExit(f"Invalid release tag {args.tag!r}")
version = args.tag[1:]
release = json.load(sys.stdin)
if release["tagName"] != args.tag:
    raise SystemExit("Release tag mismatch")
assets = {a["name"] for a in release["assets"] if a["state"] == "uploaded" and a["size"] > 0}
prefix = f"sshuttle.UI_{version}_"

# Each filename below is the existing standard download. OC uploads use the
# explicit Tauri assetNamePattern for that platform, including compound .sig extensions.
targets = [
    ("macos-15-intel", "macOS · Intel / Apple Silicon", "macOS-universal",
     "--target universal-apple-darwin --bundles dmg", [("DMG", prefix + "universal.dmg")]),
    ("windows-latest", "Windows · x64", "Windows-x64-setup",
     "--target x86_64-pc-windows-msvc --bundles nsis", [("Setup", prefix + "x64-setup.exe")]),
]
for runner, cpu, deb_arch, rpm_arch, appimage_arch in [
    ("ubuntu-22.04", "x64", "amd64", "x86_64", "amd64"),
    ("ubuntu-22.04-arm", "ARM64", "arm64", "aarch64", "aarch64"),
]:
    targets.append((runner, f"Linux · {cpu}", f"Linux-{cpu}", "--bundles deb,rpm,appimage", [
        ("DEB", prefix + deb_arch + ".deb"), ("RPM", f"sshuttle.UI-{version}-1.{rpm_arch}.rpm"),
        ("AppImage", prefix + appimage_arch + ".AppImage"),
    ]))

include = []
rows = []
for runner, platform, suffix, flags, standard in targets:
    oc_prefix = f"OpenConnect-Shuttle-UI_{version}_{suffix}"
    oc = [(label, oc_prefix + "." + filename.rsplit(".", 1)[1]) for label, filename in standard]
    columns = [platform]
    editions = [("standard", standard, "")]
    if not args.legacy:
        editions.append(("openconnect", oc, oc_prefix + "[ext]"))
    for edition, packages, pattern in editions:
        missing = [name for _, name in packages if name not in assets]
        if missing:
            print(f"{runner} ({edition}) needs {', '.join(missing)}", file=sys.stderr)
            build_args = flags
            if runner.startswith("ubuntu-"):
                bundles = [name.rsplit(".", 1)[1].lower() for name in missing]
                build_args = "--bundles " + ",".join(bundles)
            include.append({"platform": runner, "edition": edition, "args": build_args, "pattern": pattern})
        if args.notes:
            base = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
            url = f"{base}/{os.environ['GH_REPO']}/releases/download/{args.tag}"
            columns.append(" · ".join(f"[{label}]({url}/{name})" for label, name in packages))
    rows.append(" | ".join(columns))

if (args.verify or args.notes) and include:
    raise SystemExit("Release is incomplete")
if args.notes:
    start, end = "<!-- shuttle-downloads -->", "<!-- /shuttle-downloads -->"
    body = release.get("body") or ""
    if not args.legacy:
        table = "\n".join([start, "## Downloads", "",
                           "| Platform | Standard · SSH | OpenConnect · VPN + SSH |",
                           "| --- | --- | --- |", *[f"| {row} |" for row in rows], end])
        if start in body and end in body:
            left, rest = body.split(start, 1)
            body = left + table + rest.split(end, 1)[1]
        else:
            body = table + ("\n\n" + body if body else "")
    sys.stdout.write(body)
elif not args.verify:
    print(json.dumps({"include": include}, separators=(",", ":")))
