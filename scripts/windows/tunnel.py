"""Entry point for the installed Windows sshuttle client."""
import os
from pathlib import Path
import subprocess
import sys
import threading

from sshuttle import client, cmdline, helpers
from sshuttle.methods import windivert

ROOT = Path(__file__).resolve().parent
firewall_process = None


class FirewallClient(client.FirewallClient):
    def __init__(self, method_name, sudo_pythonpath):
        if method_name not in ("auto", "windivert"):
            raise helpers.Fatal("The packaged Windows engine uses WinDivert.")
        if not helpers.is_admin_user() and os.environ.get("SSHUTTLE_UI_INTERACTIVE") == "0":
            raise helpers.Fatal("Connect from the app or tray to approve the Windows firewall prompt.")
        self.auto_nets = []
        self.argv = [sys.executable, "-IB", str(ROOT / "firewall_bridge.py"), str(helpers.verbose or 0)]
        env = os.environ.copy()
        env.pop("SSHPASS", None)
        self.p = subprocess.Popen(self.argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  creationflags=subprocess.CREATE_NO_WINDOW, env=env)
        global firewall_process
        firewall_process = self.p
        self.pfile = helpers.RWPair(self.p.stdout, self.p.stdin)
        if self.pfile.readline() != b"READY windivert\n":
            self.pfile.close()
            self.p.wait()
            raise helpers.Fatal("Windows firewall setup failed. See the preceding firewall message.")
        self.method = client.get_method("windivert")
        self.method.set_firewall(self)

    def start(self):
        super().start()
        # sshuttle can block indefinitely waiting for SSH or a new connection
        # after the driver worker has died. Let the GUI observe that failure.
        def watch_firewall():
            if self.p.wait() != 0:
                print("Windows firewall stopped unexpectedly.", file=sys.stderr, flush=True)
                os._exit(1)

        threading.Thread(target=watch_firewall, daemon=True).start()
        # The SSH banner arrives before the privileged worker has installed both filters.
        print("Windows tunnel ready (WinDivert filters active).", flush=True)


def destination(method, sock):
    # The privileged driver owns the connection table. Query over the same
    # firewall protocol used for routes, without mapping elevated memory.
    ip, port = sock.getpeername()
    stream = method.firewall.pfile
    stream.write(f"PEER {ip} {port}\n".encode("ascii"))
    stream.flush()
    reply = stream.readline(128).decode("ascii").split()
    if len(reply) != 3 or reply[0] != "DEST":
        raise helpers.Fatal("Lost the Windows firewall connection.")
    return reply[1], int(reply[2])


if __name__ == "__main__":
    if os.environ.pop("SSHUTTLE_UI_WATCH_STDIN", None) == "1":
        # The GUI holds the pipe's only writer. Windows also closes it if the
        # tray process crashes. Closing this process releases both child pipes.
        def watch_gui():
            os.read(sys.stdin.fileno(), 1)
            proc = firewall_process
            if proc is not None:
                try:
                    proc.stdin.close()
                    proc.wait(timeout=3)
                except (OSError, ValueError, subprocess.TimeoutExpired):
                    pass
            os._exit(0)
        threading.Thread(target=watch_gui, daemon=True).start()
    client.FirewallClient = FirewallClient
    windivert.Method.get_tcp_dstip = destination
    sys.exit(cmdline.main())
