"""Bridge sshuttle's two stdio pipes to a single UAC-approved firewall worker."""
import ctypes
from ctypes import wintypes as w
import hmac
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import threading
import time

from _winapi import CloseHandle, GetExitCodeProcess, WaitForSingleObject, WAIT_OBJECT_0

ROOT = Path(__file__).resolve().parent


class ShellExecuteInfo(ctypes.Structure):
    _fields_ = [
        ("cbSize", w.DWORD), ("fMask", w.ULONG), ("hwnd", w.HWND),
        ("lpVerb", w.LPCWSTR), ("lpFile", w.LPCWSTR), ("lpParameters", w.LPCWSTR),
        ("lpDirectory", w.LPCWSTR), ("nShow", ctypes.c_int), ("hInstApp", w.HINSTANCE),
        ("lpIDList", w.LPVOID), ("lpClass", w.LPCWSTR), ("hkeyClass", w.HKEY),
        ("dwHotKey", w.DWORD), ("hIcon", w.HANDLE), ("hProcess", w.HANDLE),
    ]


def start_firewall(port, token, verbosity):
    info = ShellExecuteInfo()
    info.cbSize = ctypes.sizeof(info)
    info.fMask = 0x40 | 0x100  # SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC
    info.lpVerb = "open" if ctypes.windll.shell32.IsUserAnAdmin() else "runas"
    info.lpFile = sys.executable
    info.lpDirectory = str(ROOT)
    info.lpParameters = subprocess.list2cmdline([
        "-IB", str(ROOT / "firewall_worker.py"), str(port), token, str(verbosity)])
    execute = ctypes.WinDLL("shell32", use_last_error=True).ShellExecuteExW
    execute.argtypes = [ctypes.POINTER(ShellExecuteInfo)]
    execute.restype = w.BOOL
    if not execute(ctypes.byref(info)):
        raise ctypes.WinError(ctypes.get_last_error())
    return info.hProcess


def accept_worker(listener, process, token):
    listener.settimeout(0.25)
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if WaitForSingleObject(process, 0) == WAIT_OBJECT_0:
            raise OSError(f"Firewall worker exited with code {GetExitCodeProcess(process)}.")
        try:
            sock, _ = listener.accept()
        except TimeoutError:
            continue
        try:
            sock.settimeout(2)
            with sock.makefile("rb", buffering=0) as handshake:
                if hmac.compare_digest(handshake.readline(66), token.encode("ascii") + b"\n"):
                    sock.settimeout(None)
                    return sock
        except OSError:
            pass
        sock.close()
    raise TimeoutError("Windows firewall worker did not answer.")


def bridge():
    token = secrets.token_hex(32)
    verbosity = int(sys.argv[1])
    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        listener.bind(("127.0.0.1", 0))
        listener.listen(2)
        process = start_firewall(listener.getsockname()[1], token, verbosity)
        try:
            with accept_worker(listener, process, token) as sock:
                def upstream():
                    try:
                        while data := os.read(sys.stdin.fileno(), 8192):
                            sock.sendall(data)
                    except OSError:
                        pass
                    finally:
                        try:
                            sock.shutdown(socket.SHUT_WR)
                        except OSError:
                            pass

                threading.Thread(target=upstream, daemon=True).start()
                with sock.makefile("rb") as stream:
                    for line in stream:
                        out = sys.stderr.buffer if line.startswith(b"LOG ") else sys.stdout.buffer
                        out.write(line[4:] if line.startswith(b"LOG ") else line)
                        out.flush()
            WaitForSingleObject(process, 5000)
            return GetExitCodeProcess(process)
        finally:
            CloseHandle(process)


if __name__ == "__main__":
    try:
        sys.exit(bridge())
    except OSError as error:
        sys.exit(f"Windows firewall: {error}")
