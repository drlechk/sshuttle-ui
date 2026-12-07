"""Run inside an isolated Linux network namespace with sshuttle on PYTHONPATH."""
import inspect
import os
import socket
import subprocess

from sshuttle.methods import get_method

if os.readlink("/proc/self/ns/net") == os.readlink("/proc/1/ns/net"):
    raise SystemExit("Run with unshare --net so the test has its own firewall.")
subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
subprocess.run(["ip", "link", "add", "testvpn", "type", "dummy"], check=True)
subprocess.run(["ip", "addr", "add", "192.0.2.254/24", "dev", "testvpn"], check=True)
subprocess.run(["ip", "link", "set", "testvpn", "up"], check=True)
routes = [(socket.AF_INET, 24, False, "192.0.2.0", 0, 0),
          (socket.AF_INET, 32, True, "192.0.2.1", 2222, 2222)]
for backend in ["nat", "nft"]:
    method = get_method(backend)
    with socket.socket() as proxy:
        proxy.bind(("0.0.0.0", 0))
        port = proxy.getsockname()[1]
        proxy.listen()
        proxy.settimeout(1)
        # Distro sshuttle 1.1 uses user only. 2.x also accepts group.
        owner = {"user": None}
        if "group" in inspect.signature(method.setup_firewall).parameters:
            owner["group"] = None
        try:
            method.setup_firewall(port, 0, [], socket.AF_INET, routes, False, tmark="1", **owner)
            for target in [("192.0.2.1", 3003), ("192.0.2.2", 8080)]:
                with socket.create_connection(target, timeout=1) as browser, proxy.accept()[0] as peer:
                    peer.sendall(b"HTTP/1.0 200 OK\r\n\r\n")
                    assert browser.recv(32).startswith(b"HTTP/1.0 200 OK")
            with socket.socket() as transport:
                transport.settimeout(0.3)
                assert transport.connect_ex(("192.0.2.1", 2222)) != 0, "SSH was intercepted"
        finally:
            method.restore_firewall(port, socket.AF_INET, False, **owner)
        with socket.socket() as after:
            after.settimeout(0.3)
            assert after.connect_ex(("192.0.2.2", 8080)) != 0, "Filter survived teardown"
        print(f"{backend}: subnet routing, SSH transport exclusion and teardown verified")
