"""Elevated WinDivert worker. Only the firewall protocol runs in this process."""
import ctypes
import io
from ipaddress import IPv4Address
import os
import socket
import struct
import sys


class LogStream:
    def __init__(self, channel):
        self.channel = channel

    def write(self, text):
        for line in text.splitlines():
            if line:
                self.channel.sendall(b"LOG " + line.encode("utf-8", "replace") + b"\n")
        return len(text)

    def flush(self):
        pass


def bind_address(method, port, family):
    # The upstream netstat parser matches the localized word "LISTENING".
    # GetTcpTable returns MIB_TCP_STATE_LISTEN regardless of Windows language.
    size = ctypes.c_ulong(0)
    table = None
    get_table = ctypes.windll.iphlpapi.GetTcpTable
    while True:
        rc = get_table(table, ctypes.byref(size), False)
        if rc == 0:
            break
        if rc != 122:  # ERROR_INSUFFICIENT_BUFFER
            raise ctypes.WinError(rc)
        table = ctypes.create_string_buffer(size.value)
    count, = struct.unpack_from("<I", table)
    for index in range(count):
        state, addr, local_port, _, _ = struct.unpack_from("<5I", table, 4 + index * 20)
        if state == 2 and socket.ntohs(local_port & 0xffff) == port:
            return IPv4Address(struct.pack("<I", addr))
    raise OSError(f"Could not locate IPv4 TCP listener on port {port}.")


def destination_query(method, line):
    if not line.startswith("PEER "):
        return False
    _, address, port = line.split()
    ip = str(IPv4Address(address))
    port = int(port)
    if not 0 < port <= 65535:
        raise ValueError("Invalid TCP port")
    with method.conntrack.rlock:
        conn = method.conntrack.get(socket.IPPROTO_TCP, ip, port)
    if conn:
        ip, port = conn.dst_addr, conn.dst_port
    print(f"DEST {ip} {port}", flush=True)
    return True


def main():
    port, token, verbosity = sys.argv[1:]
    # The worker may start in a different security context. Use the OS system
    # directory for upstream's netstat invocation and ignore custom tunables.
    system_dir = ctypes.create_unicode_buffer(32768)
    if not ctypes.windll.kernel32.GetSystemDirectoryW(system_dir, len(system_dir)):
        raise ctypes.WinError()
    os.environ["PATH"] = system_dir.value
    os.environ.pop("WINDIVERT_MAX_CONNECTIONS", None)
    if len(token) != 64 or int(verbosity) not in range(4):
        raise ValueError("Invalid firewall arguments")
    with socket.create_connection(("127.0.0.1", int(port)), timeout=10) as channel:
        channel.settimeout(None)
        channel.sendall(token.encode("ascii") + b"\n")
        sys.stderr = LogStream(channel)
        with channel.makefile("rb") as reader, channel.makefile("wb", buffering=0) as writer:
            sys.stdin = io.TextIOWrapper(reader)
            sys.stdout = io.TextIOWrapper(writer, write_through=True)
            try:
                from sshuttle import firewall, helpers
                from sshuttle.methods import windivert
                os.environ["SSHUTTLE_FW_COM_CHANNEL"] = "stdio"
                helpers.verbose = int(verbosity)
                windivert.Method.firewall_command = destination_query
                windivert.Method._get_bind_address_for_port = bind_address
                firewall.main("windivert", False)
            except Exception as error:
                print(f"Firewall error: {error}", file=sys.stderr)
                return 1
            finally:
                sys.stdin, sys.stdout, sys.stderr = sys.__stdin__, sys.__stdout__, sys.__stderr__
    return 0


if __name__ == "__main__":
    sys.exit(main())
