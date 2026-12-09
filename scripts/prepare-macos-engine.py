"""Assemble relocatable sshuttle runtimes for Tauri's macOS bundle."""
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

TAURI = Path(__file__).resolve().parents[1] / "src-tauri"
CACHE = TAURI / "target" / "engine-downloads"
PYTHON = "3.13.18"
RELEASE = "20261201"
PYTHON_DIGESTS = {
    "aarch64": "268742d897c489ab565f7d6d00079ddf27cf5960abae4901dfb9abe51a774474",
    "x86_64": "da5273ffab2c8ea9dcade58c3f9fbf9df8cc43c7838b7d1e65b0a00b8c2e4e06",
}


def fetch(name, url, digest):
    path = CACHE / name
    if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
        return path
    with tempfile.NamedTemporaryFile(dir=CACHE) as download:
        subprocess.run(["curl", "--fail", "--location", "--silent", "--show-error",
                        "--retry", "2", "--output", download.name, url], check=True)
        if hashlib.sha256(Path(download.name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Checksum mismatch for {name}")
        shutil.copyfile(download.name, path)
    return path


def unpack(archive, directory):
    subprocess.run(["/usr/bin/tar", "-xzf", archive, "-C", directory], check=True)


def bundle_openconnect(arch, bin_dir, work):
    # Build both architectures from the same sources. Only Apple system
    # libraries may appear in the final executable's load commands.
    oc = fetch("openconnect-9.21.tar.gz",
               "https://www.infradead.org/openconnect/download/openconnect-9.21.tar.gz",
               "5b32369467db6e5f317aa1ed12cfcbb81ed00bdbc765450b6bfcbdc300944a58")
    tls = fetch("openssl-3.5.10.tar.gz",
                "https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz",
                "809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03")
    script = fetch("vpnc-script-ce9e961b",
                   "https://gitlab.com/openconnect/vpnc-scripts/-/raw/ce9e961bd0f6b867e1c7c35f78f6fb973f6ff101/vpnc-script",
                   "f0c4d936a382f07711263242699b5e2d85d1ace37136bb78785d352997c17742")
    unpack(tls, work)
    unpack(oc, work)
    openssl = work / "openssl-3.5.10"
    openconnect = work / "openconnect-9.21"
    subprocess.run(["/usr/bin/patch", "-p1", "-i", str(TAURI.parent / "scripts/macos-openconnect-trust.patch")],
                   cwd=openconnect, check=True)
    target = "arm64" if arch == "aarch64" else arch
    sdk = subprocess.check_output(["xcrun", "--show-sdk-path"], text=True).strip()
    env = dict(os.environ, CC="/usr/bin/clang", CFLAGS=f"-O2 -arch {target}",
               MACOSX_DEPLOYMENT_TARGET="11.0" if target == "arm64" else "10.15",
               PKG_CONFIG_LIBDIR="/var/empty", PKG_CONFIG_PATH="",
               LIBXML2_CFLAGS=f"-I{sdk}/usr/include/libxml2", LIBXML2_LIBS="-lxml2")
    jobs = f"-j{min(os.cpu_count() or 2, 12)}"
    subprocess.run(["/usr/bin/perl", "./Configure", f"darwin64-{target}-cc",
                    "no-shared", "no-module", "no-tests", "no-autoload-config",
                    "--openssldir=/etc/ssl"], cwd=openssl, env=env, check=True)
    subprocess.run(["make", jobs, "build_libs"], cwd=openssl, env=env, check=True)
    # Keep OpenSSL on the linker search path. Passing the .a files directly
    # makes Darwin libtool put entire archives inside libopenconnect.a.
    env.update(OPENSSL_CFLAGS=f"-I{openssl}/include", OPENSSL_LIBS=f"-L{openssl} -lssl -lcrypto -ldl -lz -pthread -framework Security -framework CoreFoundation",
               ac_cv_func_strchrnul="no")  # Use OpenConnect's fallback on pre-15.4 macOS.
    subprocess.run(["./configure", f"--host={arch}-apple-darwin", "--with-openssl", "--disable-shared", "--enable-static",
                    "--with-system-cafile=/etc/ssl/cert.pem", "--with-vpnc-script=/bin/false",
                    "--disable-nls", "--without-lz4", "--without-libproxy", "--without-stoken",
                    "--without-libpskc", "--without-libpcsclite", "--without-gssapi", "--with-builtin-json"],
                   cwd=openconnect, env=env, check=True)
    subprocess.run(["make", jobs, "openconnect"], cwd=openconnect, env=env, check=True)
    binary = bin_dir / "openconnect"
    shutil.copy2(openconnect / "openconnect", binary)
    subprocess.run(["lipo", binary, "-verify_arch", target], check=True)
    linked = subprocess.check_output(["otool", "-L", binary], text=True).splitlines()[1:]
    if any(not line.strip().startswith(("/usr/lib/", "/System/Library/")) for line in linked):
        raise ValueError(f"OpenConnect contains a non-system dependency: {linked}")
    shutil.copyfile(script, bin_dir / "vpnc-script")
    (bin_dir / "vpnc-script").chmod(0o755)
    shutil.copyfile(openconnect / "COPYING.LGPL", bin_dir.parent / "OpenConnect-LICENSE")
    shutil.copyfile(openssl / "LICENSE.txt", bin_dir.parent / "OpenSSL-LICENSE")


def build_runtime(arch, sshuttle, sshpass, work):
    name = f"cpython-{PYTHON}+{RELEASE}-{arch}-apple-darwin-install_only_stripped.tar.gz"
    python = fetch(name, f"https://github.com/astral-sh/python-build-standalone/releases/download/{RELEASE}/{name}",
                   PYTHON_DIGESTS[arch])
    unpack(python, work)
    unpack(sshuttle, work)
    unpack(sshpass, work)
    runtime = work / "runtime"
    bin_dir = runtime / "bin"
    bin_dir.mkdir(parents=True)
    lib = Path("lib/python3.13")
    # This interpreter statically includes the native modules sshuttle needs.
    shutil.copy2(work / "python/bin/python3.13", bin_dir)
    shutil.copytree(work / "python" / lib, runtime / lib,
                    ignore=shutil.ignore_patterns("site-packages", "__pycache__", "ensurepip",
                                                  "idlelib", "tkinter", "lib-dynload", "config-3.13-*"))
    # CPython uses this directory to locate its platform library tree.
    # Tauri copies files, so retain a landmark even without extension DLLs.
    extensions = runtime / lib / "lib-dynload"
    extensions.mkdir()
    (extensions / "runtime.marker").touch()
    shutil.copytree(work / "sshuttle-2.0.0/sshuttle", runtime / lib / "site-packages/sshuttle")
    # Apply the macOS PF fixes to the pinned runtime before bundling.
    subprocess.run(["/usr/bin/patch", "-p1", "-i", str(TAURI.parent / "scripts/macos-pf.patch")],
                   cwd=runtime / lib / "site-packages/sshuttle", check=True)
    packages = runtime / lib / "site-packages"
    subprocess.run(["/usr/bin/patch", "-p1", "-i", str(TAURI.parent / "scripts/macos-bonjour.patch")],
                   cwd=packages / "sshuttle", check=True)
    shutil.copytree(TAURI.parent / "scripts/bonjour", packages / "sshuttle/bonjour",
                    ignore=shutil.ignore_patterns("__pycache__"))
    # The GUI authorizes the firewall subprocess in the same process that
    # will run sudo. Terminal launches keep upstream's normal sudo/tty flow.
    client = runtime / lib / "site-packages/sshuttle/client.py"
    source = client.read_text()
    hook = "        # Try all commands in argv_tries in order."
    if source.count(hook) != 1:
        raise ValueError("Unexpected sshuttle firewall launcher")
    client.write_text(source.replace(hook, """        gui = os.environ.get('SSHUTTLE_UI_FIREWALL_HELPER')
        if gui and not is_admin_user():
            argv_tries = [[gui, '--sshuttle-ui-firewall', str(helpers.verbose or 0)]]

""" + hook))
    # Preserve the launcher path as argv[0]. sshuttle re-executes it to start
    # its firewall manager, including when sudo sanitizes the environment.
    launcher = bin_dir / "sshuttle"
    launcher.write_text("""#!/bin/sh
exec "${0%/*}/python3.13" -IB -c 'import sys; sys.argv.pop(0); from sshuttle.cmdline import main; sys.exit(main())' "$0" "$@"
""")
    launcher.chmod(0o755)
    darwin_arch = "arm64" if arch == "aarch64" else arch
    min_os = "11.0" if arch == "aarch64" else "10.15"
    env = dict(os.environ, CC="/usr/bin/clang", CFLAGS=f"-O2 -arch {darwin_arch}",
               MACOSX_DEPLOYMENT_TARGET=min_os, ac_cv_func_malloc_0_nonnull="yes")
    sources = work / "sshpass-1.10"
    subprocess.run(["./configure", f"--host={arch}-apple-darwin"], cwd=sources, env=env, check=True,
                   stdout=subprocess.DEVNULL)
    subprocess.run(["make", "sshpass"], cwd=sources, env=env, check=True)
    shutil.copy2(sources / "sshpass", bin_dir)
    for archive in [sshuttle, sshpass]:
        shutil.copy2(archive, runtime)
    for binary in ["python3.13", "sshpass"]:
        subprocess.run(["lipo", bin_dir / binary, "-verify_arch", darwin_arch], check=True)
    if os.environ.get("VITE_SHUTTLE_EDITION") != "standard":
        bundle_openconnect(arch, bin_dir, work)
    return runtime


def main():
    CACHE.mkdir(parents=True, exist_ok=True)
    sshuttle = fetch("sshuttle-2.0.0.tar.gz",
                     "https://files.pythonhosted.org/packages/0b/80/a656e8958cd35102aeaa2e5c4edf6d781d806df58650fa4368c8102df47d/sshuttle-2.0.0.tar.gz",
                     "7347ff01093d471c4e9a299b9c7abd4a18eac4fddfd4cf868bedc623cab71091")
    sshpass = fetch("sshpass-1.10.tar.gz",
                    "https://deb.debian.org/debian/pool/main/s/sshpass/sshpass_1.10.orig.tar.gz",
                    "ad1106c203cbb56185ca3bad8c6ccafca3b4064696194da879f81c8d7bdfeeda")
    target = os.environ.get("TAURI_ENV_ARCH", platform.machine())
    if target == "arm64":
        target = "aarch64"
    arches = list(PYTHON_DIGESTS) if target == "universal" else [target]
    dest_root = TAURI / ("engine-standard" if os.environ.get("VITE_SHUTTLE_EDITION") == "standard" else "engine")
    for arch in arches:
        with tempfile.TemporaryDirectory(dir=CACHE) as temp:
            payload = build_runtime(arch, sshuttle, sshpass, Path(temp))
            dest = dest_root / arch
            if dest.exists():
                shutil.rmtree(dest)
            payload.rename(dest)


if __name__ == "__main__":
    main()
