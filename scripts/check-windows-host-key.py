"""Check the installed Windows client against a loopback SSH server in CI."""
import ctypes
from ctypes import wintypes as w
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time

import paramiko


class Server(paramiko.ServerInterface):
    def __init__(self):
        self.authenticated = threading.Event()

    def check_auth_none(self, username):
        self.authenticated.set()
        return paramiko.AUTH_FAILED


def respond_to_dialog(client, fingerprint, button):
    ui = ctypes.windll.user32
    ui.FindWindowExW.argtypes = [w.HWND, w.HWND, w.LPCWSTR, w.LPCWSTR]
    ui.FindWindowExW.restype = w.HWND
    product_name = "sshuttle UI" if os.environ.get("VITE_SHUTTLE_EDITION") == "standard" else "OC sshuttle UI"
    for _ in range(200):
        if client.poll() is not None:
            raise RuntimeError(client.stderr.read().decode(errors="replace"))
        dialog = ui.FindWindowExW(None, None, "#32770", f"{product_name} · SSH host verification")
        if dialog:
            label = None
            while label := ui.FindWindowExW(dialog, label, "Static", None):
                text = ctypes.create_unicode_buffer(8192)
                ui.GetWindowTextW(w.HWND(label), text, len(text))
                if fingerprint in text.value and "127.0.0.1" in text.value:
                    # WM_COMMAND from the Yes (6) or No (7) button.
                    assert ui.PostMessageW(w.HWND(dialog), 0x0111, button, 0)
                    return
        time.sleep(0.1)
    raise RuntimeError("The installed client did not display the SSH host and fingerprint")


def probe(listener, key, database, button=None):
    server = Server()

    def serve():
        peer, _ = listener.accept()
        with peer, paramiko.Transport(peer) as transport:
            transport.add_server_key(key)
            transport.start_server(event=threading.Event(), server=server)
            transport.join(30)

    worker = threading.Thread(target=serve, daemon=True)
    worker.start()
    env = dict(os.environ, SSH_ASKPASS=str(app), SSH_ASKPASS_REQUIRE="force",
               SSHUTTLE_UI_SSH_ASKPASS="1", SSHUTTLE_UI_INTERACTIVE=str(int(button is not None)))
    cmd = [app.parent / "windows-runtime/ssh.exe", "-F", "none", "-p", str(listener.getsockname()[1]),
           "-o", "StrictHostKeyChecking=ask", "-o", f'UserKnownHostsFile="{database.as_posix()}"',
           "-o", "GlobalKnownHostsFile=none", "-o", "PreferredAuthentications=none",
           "-T", "fixture@127.0.0.1", "exit"]
    with subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, env=env, creationflags=subprocess.CREATE_NO_WINDOW) as client:
        try:
            if button is not None:
                respond_to_dialog(client, key.fingerprint, button)
            _, stderr = client.communicate(timeout=20)
        finally:
            client.kill()
    worker.join(5)
    assert not worker.is_alive()
    return server.authenticated.is_set(), stderr.decode(errors="replace")


app = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory() as temp, socket.socket() as listener:
    database = Path(temp) / "known_hosts"
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    key = paramiko.RSAKey.generate(2048)
    for button in (None, 7):
        reached_auth, log = probe(listener, key, database, button)
        assert not reached_auth and "Host key verification failed" in log and not database.exists(), log
    reached_auth, log = probe(listener, key, database, 6)
    assert reached_auth and key.get_base64() in database.read_text(), log
    saved = database.read_bytes()
    reached_auth, log = probe(listener, key, database)
    assert reached_auth and database.read_bytes() == saved, log
    reached_auth, log = probe(listener, paramiko.RSAKey.generate(2048), database)
    assert not reached_auth and "REMOTE HOST IDENTIFICATION HAS CHANGED" in log and database.read_bytes() == saved, log
print("Windows SSH host dialog, Yes/No, known_hosts persistence and changed-key rejection verified.")
