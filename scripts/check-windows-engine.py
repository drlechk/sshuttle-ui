"""Run with the installed embedded python.exe on an elevated Windows CI runner."""
import ctypes
from importlib.metadata import version
import os
from pathlib import Path
import socket
import subprocess
import sys

from sshuttle import helpers
from tunnel import FirewallClient, destination

helpers.verbose = 2
root = Path(sys.executable).parent
assert ctypes.windll.shell32.IsUserAnAdmin(), "Run the native driver check on an elevated test runner"
assert sys.maxsize > 2**32
os.environ["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32")
output = subprocess.check_output([sys.executable, "-IB", root / "tunnel.py", "--version"], text=True)
assert output.strip() == version("sshuttle") == "2.0.0"
subprocess.run([root / "ssh.exe", "-V"], check=True)

# Exercise the packaged bridge, real driver and graceful EOF teardown. Only
# the documentation address is included in the transient WinDivert filter.
with socket.socket() as listener:
    listener.bind(("0.0.0.0", 0))
    listener.listen()
    fw = FirewallClient("windivert", False)
    try:
        fw.setup([(socket.AF_INET, "192.0.2.1", 32, 0, 0)], [], [],
                 0, listener.getsockname()[1], 0, 0, False, None, None, "1")
        fw.start()
        with socket.create_connection(("127.0.0.1", listener.getsockname()[1])) as probe:
            with listener.accept()[0] as peer:
                assert destination(fw.method, peer) == probe.getsockname()
    finally:
        fw.done()
print("Installed x64 runtime, SSH, WinDivert, firewall lookup and disconnect verified.")
