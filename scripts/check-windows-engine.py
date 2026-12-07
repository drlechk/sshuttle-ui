"""Run with the installed embedded python.exe on an elevated Windows CI runner."""
import ctypes
from importlib.metadata import version
import os
from pathlib import Path
import socket
import subprocess
import sys

import winreg
from sshuttle import helpers
from sshuttle.methods.windivert import repr_pkt
from pydivert import Packet
from tunnel import FirewallClient, destination

helpers.verbose = 2
root = Path(sys.executable).parent
assert ctypes.windll.shell32.IsUserAnAdmin(), "Run the native driver check on an elevated test runner"
assert sys.maxsize > 2**32
os.environ["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32")
output = subprocess.check_output([sys.executable, "-IB", root / "tunnel.py", "--version"], text=True)
assert output.strip() == version("sshuttle") == "2.0.0"
subprocess.run([root / "ssh.exe", "-V"], check=True)

# Exercise the packaged VPN worker, including its private console, named pipe
# and first TLS write, without depending on an external VPN or credentials.
if os.environ.get("VITE_SHUTTLE_EDITION") == "standard":
    assert not (root / "openconnect").exists()
    assert not (root / "openconnect_session.py").exists()
else:
    vpn_version = subprocess.check_output([root / "openconnect/openconnect.exe", "--version"], text=True)
    assert "OpenConnect version v9.21" in vpn_version
    with socket.socket() as gateway:
        gateway.bind(("127.0.0.1", 0))
        gateway.listen()
        gateway.settimeout(15)
        endpoint = f"https://127.0.0.1:{gateway.getsockname()[1]}"
        with subprocess.Popen([sys.executable, "-IB", root / "openconnect_session.py",
                               "--protocol=anyconnect", "--non-inter", "--passwd-on-stdin",
                               "--user", "fixture", "--", endpoint], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as vpn:
            try:
                vpn.stdin.write("synthetic-ü\n123456\n".encode())
                vpn.stdin.flush()
                with gateway.accept()[0] as peer:
                    peer.settimeout(10)
                    assert peer.recv(1) == b"\x16", "Expected a TLS ClientHello"
            finally:
                vpn.stdin.close()
                vpn.wait(timeout=12)
            assert int(vpn.stdout.read().strip()) > 0, "Worker did not report the VPN process ID"
            assert b"synthetic-" not in vpn.stderr.read()
    print("Bundled OpenConnect version, Windows worker, TLS startup and teardown verified.")

# Exercise verbose TCP formatting even on runners that cannot load the driver.
syn = Packet(bytes.fromhex("450000280000000040060000c0000201c0000202"
                           "c0000bb800000001000000005002200000000000"))
assert "WZ=8192" in repr_pkt(syn)

# Opening even an empty filter would pre-load the driver and mask first-connect failures.
if "--allow-disabled-driver" in sys.argv:
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Services\WinDivert") as service:
            if winreg.QueryValueEx(service, "Start")[0] == 4:  # SERVICE_DISABLED
                print("::warning::Windows disabled the WinDivert service. "
                      "The live driver and tunnel checks were skipped on this runner.")
                sys.exit(0)
    except FileNotFoundError:
        pass  # The worker will install the driver on first use.

# Exercise the packaged bridge, real driver and graceful EOF teardown. Only
# the documentation address is included in the transient WinDivert filter.
with socket.socket() as listener:
    listener.bind(("0.0.0.0", 0))
    listener.listen()
    listener.settimeout(8)
    fw = FirewallClient("windivert", False)
    try:
        target = ("192.0.2.1", 3000)
        fw.setup([(socket.AF_INET, "192.0.2.0", 24, 0, 0)],
                 [(socket.AF_INET, target[0], 32, 22, 22)], [],
                 0, listener.getsockname()[1], 0, 0, False, None, None, "1")
        fw.start()
        with socket.create_connection(("127.0.0.1", listener.getsockname()[1])) as probe:
            with listener.accept()[0] as peer:
                assert destination(fw.method, peer) == probe.getsockname()
        # Exercise the actual redirection and reverse path as well as the control pipe.
        with socket.create_connection(target, timeout=8) as browser:
            with listener.accept()[0] as peer:
                peer.settimeout(8)
                assert destination(fw.method, peer) == target
                with peer.makefile("rb") as request:
                    browser.sendall(b"GET / HTTP/1.0\r\n\r\n")
                    assert request.readline() == b"GET / HTTP/1.0\r\n"
                    assert request.readline() == b"\r\n"
                peer.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nOK")
                with browser.makefile("rb") as response:
                    assert response.readline() == b"HTTP/1.0 200 OK\r\n"
                    assert response.readline() == b"Content-Length: 2\r\n"
                    assert response.readline() == b"\r\n"
                    assert response.read(2) == b"OK"
    finally:
        fw.done()
print("Installed x64 runtime, SSH, WinDivert, firewall lookup and disconnect verified.")
