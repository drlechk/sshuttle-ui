"""Supervise the bundled OpenConnect CLI across the Windows UAC boundary."""
import ctypes
from ctypes import wintypes as w
import io
import json
import msvcrt
from multiprocessing.connection import Listener, PipeConnection
import os
from pathlib import Path
import re
import secrets
import signal
import subprocess
import sys
import threading
from urllib.parse import urlsplit
import _winapi

from firewall_bridge import start_worker

ROOT = Path(__file__).resolve().parent
KERNEL = ctypes.WinDLL("kernel32", use_last_error=True)
PREFIX = r"\\.\pipe\oc-shuttle-"
FLAGS = ["--protocol=anyconnect", "--non-inter", "--passwd-on-stdin", "--user"]


def bridge():
    name = secrets.token_hex(16)
    # Keep secrets out of the command line and of the elevated process's
    # environment. Authenticate the named pipe against ShellExecuteEx's handle.
    control = sys.stdin.buffer.raw
    passwords = [control.readline(1025).decode("utf8").removesuffix("\n") for _ in range(2)]
    cancelled = threading.Event()
    def read_control():
        control.read(1)
        cancelled.set()
    threading.Thread(target=read_control, daemon=True).start()
    with Listener(PREFIX + name, family="AF_PIPE") as listener:
        handle = start_worker("openconnect_session.py", ["--worker", name])
        try:
            expected = KERNEL.GetProcessId(w.HANDLE(handle))
            paired = threading.Event()
            def watch_worker():
                _winapi.WaitForSingleObject(handle, _winapi.INFINITE)
                if not paired.is_set():
                    os._exit(_winapi.GetExitCodeProcess(handle) or 1)
            threading.Thread(target=watch_worker, daemon=True).start()
            while True:
                conn = listener.accept()
                pid = w.DWORD()
                if (expected and KERNEL.GetNamedPipeClientProcessId(w.HANDLE(conn.fileno()), ctypes.byref(pid))
                        and pid.value == expected):
                    break
                conn.close()
            with conn:
                paired.set()
                if cancelled.is_set():
                    return 1
                conn.send_bytes(json.dumps([sys.argv[1:], passwords]).encode())
                def stop_on_eof():
                    cancelled.wait()
                    try:
                        conn.send_bytes(b"stop")
                    except OSError:
                        pass
                threading.Thread(target=stop_on_eof, daemon=True).start()
                try:
                    while True:
                        sys.stderr.buffer.write(conn.recv_bytes(65536))
                        sys.stderr.buffer.flush()
                except EOFError:
                    pass
            _winapi.WaitForSingleObject(handle, 8000)
            return _winapi.GetExitCodeProcess(handle)
        finally:
            _winapi.CloseHandle(handle)


class Key(ctypes.Structure):
    _fields_ = [("down", w.BOOL), ("repeat", w.WORD), ("vk", w.WORD),
                ("scan", w.WORD), ("unit", w.WORD), ("state", w.DWORD)]


class Input(ctypes.Structure):
    _fields_ = [("kind", w.WORD), ("key", Key)]


def enter_passwords(console, passwords):
    # OpenConnect reads Unicode lines with ReadConsoleW. Feed its private,
    # hidden console, independently of the user's Windows ANSI code page.
    units = ("\r".join(p for p in passwords if p) + "\r").encode("utf-16-le")
    records = (Input * (len(units) // 2))()
    for i, record in enumerate(records):
        unit = int.from_bytes(units[i*2:i*2+2], "little")
        record.kind = 1  # KEY_EVENT
        record.key = Key(True, 1, 13 if unit == 13 else 0, 0, unit, 0)
    count = w.DWORD()
    if not KERNEL.WriteConsoleInputW(w.HANDLE(msvcrt.get_osfhandle(console.fileno())),
                                     records, len(records), ctypes.byref(count)) or count.value != len(records):
        raise ctypes.WinError(ctypes.get_last_error())


def worker(name):
    if not re.fullmatch("[0-9a-f]{32}", name):
        return 2
    # Identification-only prevents a pipe server impersonating the elevated client.
    h = _winapi.CreateFile(PREFIX + name, _winapi.GENERIC_READ | _winapi.GENERIC_WRITE, 0, 0,
                           _winapi.OPEN_EXISTING, _winapi.FILE_FLAG_OVERLAPPED | 0x110000, 0)
    _winapi.SetNamedPipeHandleState(h, _winapi.PIPE_READMODE_MESSAGE, None, None)
    with PipeConnection(h) as conn:
        args, passwords = json.loads(conn.recv_bytes(32768))
        if (len(args) not in (7, 9) or args[:4] != FLAGS or args[-2] != "--"
                or (len(args) == 9 and args[5] != "--authgroup")
                or not all(isinstance(s, str) and s.isprintable() for s in args)
                or urlsplit(args[-1]).scheme != "https" or not urlsplit(args[-1]).hostname
                or len(passwords) != 2 or not passwords[0]
                or any(not isinstance(p, str) or any(c in p for c in "\r\n\0")
                       or len(p.encode()) > 1023 for p in passwords)):
            return 2
        # A console control event must never be broadcast to another application.
        processes = (w.DWORD * 2)()
        if KERNEL.GetConsoleProcessList(processes, 2) != 1:
            KERNEL.FreeConsole()
            if not KERNEL.AllocConsole():
                raise ctypes.WinError(ctypes.get_last_error())
        KERNEL.GetConsoleWindow.restype = w.HWND
        ctypes.windll.user32.ShowWindow(w.HWND(KERNEL.GetConsoleWindow()), 0)
        signal.signal(signal.SIGINT, lambda *_: None)
        oc = ROOT / "openconnect"
        system_dir = ctypes.create_unicode_buffer(32768)
        if not KERNEL.GetSystemDirectoryW(system_dir, len(system_dir)):
            raise ctypes.WinError(ctypes.get_last_error())
        system = Path(system_dir.value)
        env = {"SystemRoot": str(system.parent), "PATH": os.pathsep.join(map(str, [system, system / "Wbem"])),
               "COMSPEC": str(system / "cmd.exe"), "LC_ALL": "C"}
        with io.FileIO("CONIN$", "r+") as console:
            enter_passwords(console, passwords)
            child = subprocess.Popen([str(oc / "openconnect.exe"), *args], cwd=oc, env=env,
                                     stdin=console, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            def stop():
                try:
                    conn.recv_bytes(4)
                except (EOFError, OSError):
                    pass
                if child.poll() is None:
                    KERNEL.GenerateConsoleCtrlEvent(0, 0)
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
            threading.Thread(target=stop, daemon=True).start()
            try:
                for line in child.stdout:
                    # Only forward diagnostics consumed by the fixed-message UI.
                    if line.startswith((b"Connected to ", b"Configured as ")) or any(
                        part in line for part in (b"ertificate verif", b"Failed to connect to",
                                                  b"Failed to resolve", b"TUN", b"vpnc-script")):
                        conn.send_bytes(line[:4095].rstrip() + b"\n")
                return child.wait()
            finally:
                child.stdout.close()
                if child.poll() is None:
                    KERNEL.GenerateConsoleCtrlEvent(0, 0)
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait()


if __name__ == "__main__":
    try:
        sys.exit(worker(sys.argv[2]) if sys.argv[1:2] == ["--worker"] else bridge())
    except (OSError, EOFError, ValueError):
        print("UAC: Windows VPN session unavailable.", file=sys.stderr)
        sys.exit(1)
