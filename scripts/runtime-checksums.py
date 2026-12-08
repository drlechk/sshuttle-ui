"""List SHA-256 sums of the runtime files in the release DMGs and NSIS installers."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile


def runtime_checksums(installer):
    directory = "engine" if installer.suffix == ".dmg" else "windows-runtime"
    with tempfile.TemporaryDirectory() as work:
        subprocess.run(["7z", "x", "-y", f"-o{work}", f"-ir!{directory}", str(installer)],
                       stdout=subprocess.DEVNULL, check=True)
        roots = [p for p in Path(work).rglob(directory) if p.is_dir()]
        if len(roots) != 1:
            raise ValueError(f"Expected one {directory} in {installer.name}")
        root = roots[0]
        if directory == "engine":
            binaries = [root / arch / "bin" for arch in ("aarch64", "x86_64")]
            required = [d / name for d in binaries for name in ("sshuttle", "python3.13")]
            vpn = [d / "openconnect" for d in binaries]
        else:
            required = [root / "python.exe", root / "tunnel.py"]
            vpn = [root / "openconnect/openconnect.exe"]
        if installer.name.startswith("OpenConnect-Shuttle-UI_"):
            required.extend(vpn)
        for path in required:
            if not path.is_file():
                raise ValueError(f"Missing {path.relative_to(root)} in {installer.name}")
        for path in sorted(root.rglob("*")):
            if path.is_file():
                name = path.relative_to(root.parent).as_posix()
                # NSIS stages this driver under a temporary name before installing it.
                if name.endswith("/WinDivert64.sys.incoming"):
                    name = name.removesuffix(".incoming")
                with path.open("rb") as stream:
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                print(f"{digest}  {installer.name}/{name}")


if __name__ == "__main__":
    for argument in sys.argv[1:]:
        runtime_checksums(Path(argument))
