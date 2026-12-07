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
    # Darwin's "pass out quick" stops at the first matching rule. In 2.0.0
    # the PF backend still emits the broadest subnet first, shadowing host
    # and port exclusions. Use sshuttle's own most-specific-first ordering.
    pf = runtime / lib / "site-packages/sshuttle/methods/pf.py"
    source = pf.read_text()
    ordering = "sorted(subnets, key=subnet_weight)"
    if source.count(ordering) != 1:
        raise ValueError("Unexpected sshuttle PF rule ordering")
    pf.write_text(source.replace(ordering, "sorted(subnets, key=subnet_weight, reverse=True)"))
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
    for arch in arches:
        with tempfile.TemporaryDirectory(dir=CACHE) as temp:
            payload = build_runtime(arch, sshuttle, sshpass, Path(temp))
            dest = TAURI / "engine" / arch
            if dest.exists():
                shutil.rmtree(dest)
            payload.rename(dest)


if __name__ == "__main__":
    main()
