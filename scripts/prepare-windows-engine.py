"""Stage the relocatable native AMD64 tunnel runtime for the Windows installer."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "src-tauri/target/windows-downloads"
DEST = ROOT / "src-tauri/windows-runtime"
PACKAGES = {
    "openconnect-9.21-x64.exe": (
        "https://gitlab.com/openconnect/openconnect/-/jobs/artifacts/v9.21/raw/openconnect-installer-MinGW64-GnuTLS.exe?job=MinGW64%2FGnuTLS",
        "6ee9e8eb9bc59ef70bb0717df7f99703f8a2ccd11d8e45d58a61f9a2e6ef7d00"),
    "python-3.14.7-embed-amd64.zip": (
        "https://www.python.org/ftp/python/3.14.7/python-3.14.7-embed-amd64.zip",
        "d297e5ff019966817ad8502465176139f2d3d840fa4ed84b13bed399a6ab1f15"),
    "sshuttle.whl": (
        "https://files.pythonhosted.org/packages/25/1d/c409e26b9d5d26e6f07466c3d4662abb1c3ca4810424f66f38e1b5e54f33/sshuttle-2.0.0-py3-none-any.whl",
        "506a8cad2f047ca42f0d784654cb3459e2193bfad79d0a03734e0e07473f2bbb"),
    "pydivert.whl": (
        "https://files.pythonhosted.org/packages/57/5e/265b9ebe688220ee3b2d591736b546c7698c03b47deff525fff9270b63f9/pydivert-4.0.1-py3-none-win_amd64.whl",
        "848e8da98a39b4da056758f51b53af33cdf027d8c55eff19d910922b61347db1"),
    "OpenSSH-Win64.zip": (
        "https://github.com/PowerShell/Win32-OpenSSH/releases/download/10.4.0.0p1-Preview/OpenSSH-Win64.zip",
        "b67ff8becd203502190ec42ac7787c24c2cd3325ed7700485fe7a1c83d2a7957"),
}


def fetch(name):
    url, digest = PACKAGES[name]
    path = CACHE / name
    if path.exists() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
        return path
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        download = Path(tmp) / name
        subprocess.run(["curl.exe" if os.name == "nt" else "curl", "--fail", "--location",
                        "--silent", "--show-error", "--retry", "2", "--output", str(download), url], check=True)
        if hashlib.sha256(download.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Checksum mismatch: {name}")
        download.replace(path)
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--installer", action="store_true", help="Stage the driver for the NSIS install hook")
    args = parser.parse_args()
    if os.getenv("TAURI_ENV_ARCH", "x86_64") != "x86_64":
        raise SystemExit("The Windows runtime requires the x86_64 target.")
    CACHE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        stage = Path(tmp) / "runtime"
        stage.mkdir()
        with ZipFile(fetch("python-3.14.7-embed-amd64.zip")) as archive:
            archive.extractall(stage)
        # Keep the embedded interpreter isolated from the registry, user site and PYTHONPATH.
        (stage / "python314._pth").write_text("python314.zip\n.\npackages\n", encoding="ascii")
        for wheel in ["sshuttle.whl", "pydivert.whl"]:
            with ZipFile(fetch(wheel)) as archive:
                archive.extractall(stage / "packages")
        # Apply the Windows packet-formatting and reply-path fixes to the pinned wheel.
        patch = (ROOT / "scripts/windows-windivert.patch").read_text(encoding="utf-8")
        subprocess.run(["git", "apply", "--no-index", "--directory", stage.relative_to(ROOT).as_posix()],
                       input=patch.encode("utf-8"), cwd=ROOT, check=True)
        if args.installer:
            driver = stage / "packages/pydivert/windivert_dll/WinDivert64.sys"
            driver.rename(driver.with_suffix(".sys.incoming"))
        with ZipFile(fetch("OpenSSH-Win64.zip")) as archive:
            for file in ["ssh.exe", "ssh-sk-helper.exe", "ssh-pkcs11-helper.exe", "libcrypto.dll",
                         "LICENSE.txt", "NOTICE.txt"]:
                (stage / ("OpenSSH-" + file if file.endswith(".txt") else file)).write_bytes(
                    archive.read(f"OpenSSH-Win64/{file}"))
        with_vpn = os.environ.get("VITE_SHUTTLE_EDITION") != "standard"
        if with_vpn:
            # Extract the pinned upstream CLI, libraries, Wintun and route script
            # without running its installer or altering a system OpenConnect install.
            seven_zip = shutil.which("7z") or shutil.which("7zz")
            if not seven_zip:
                raise SystemExit("Install 7-Zip to package the OpenConnect Windows runtime.")
            oc = stage / "openconnect"
            subprocess.run([seven_zip, "e", "-y", f"-o{oc}", str(fetch("openconnect-9.21-x64.exe")),
                            "openconnect.exe", "*.dll", "vpnc-script-win.js", "-x!$PLUGINSDIR/*"],
                           stdout=subprocess.DEVNULL, check=True)
            for name in ["openconnect.exe", "libopenconnect-5.dll", "wintun.dll", "vpnc-script-win.js"]:
                if not (oc / name).is_file():
                    raise ValueError(f"OpenConnect package missing {name}")
        for file in (ROOT / "scripts/windows").glob("*.py"):
            if with_vpn or file.name != "openconnect_session.py":
                shutil.copyfile(file, stage / file.name)
        if DEST.exists():
            shutil.rmtree(DEST)
        stage.rename(DEST)


if __name__ == "__main__":
    main()
