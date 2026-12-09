"""Consume the Gatekeeper v1 catalogue on a channel of the existing SSH session."""
import ipaddress
import json
import re
import socket
import time
from urllib.parse import urlsplit

from sshuttle import ssnet
from sshuttle.firewall import subnet_weight
from sshuttle.helpers import log

from .publisher import Publisher

CATALOG = b'shuttle-gatekeeper.services.v1'
TCP_TYPE = re.compile(r'_[a-zA-Z0-9-]{1,15}\._tcp')
MAX_SNAPSHOT = 1024 * 1024
# Gatekeeper sends a complete JSON line every ten seconds.
STREAM_TIMEOUT = 35
RETRY = 10
SCHEMES = {'_smb._tcp': 'smb', '_ipp._tcp': 'ipp', '_ipps._tcp': 'ipps',
           '_pdl-datastream._tcp': 'socket', '_http._tcp': 'http', '_https._tcp': 'https'}


def connection_address(row):
    scheme = SCHEMES.get(row['regtype'], 'tcp')
    base = f"{scheme}://{row['ip']}:{row['port']}"
    address = row.get('address')
    if isinstance(address, str) and len(address) <= 4096 and address.isprintable():
        try:
            parts = urlsplit(address)
            if parts.scheme == scheme and parts.netloc == base.split('://', 1)[1]:
                return address
        except ValueError:
            pass
    return base


def routes(fw):
    rules = []
    for excluded, entries in [(False, fw.subnets_include + fw.auto_nets),
                              (True, fw.subnets_exclude)]:
        for family, ip, width, first, last in entries:
            if family == socket.AF_INET:
                rank = subnet_weight((family, width, excluded, ip, first, last))
                net = ipaddress.ip_network((ip, width), strict=False)
                rules.append((rank, net, first, last, excluded))
    return sorted(rules, key=lambda rule: rule[0], reverse=True)


def service(row, rules):
    if not isinstance(row, dict):
        return None
    try:
        name = row['name'].encode('utf-8')
        regtype = row['regtype']
        port = row['port']
        if not isinstance(row['ip'], str):
            return None
        addr = ipaddress.IPv4Address(row['ip'])
        if (not name or len(name) > 63 or b'\0' in name or not TCP_TYPE.fullmatch(regtype)
                or type(port) is not int or not 1 <= port <= 65535
                or addr.is_loopback or addr.is_link_local or addr.is_multicast
                or addr.is_unspecified or addr.is_reserved):
            return None
        if not next((not excluded for _, net, first, last, excluded in rules
                     if addr in net and (not first or first <= port <= last)), False):
            return None
        fields = row.get('txt', [])
        if not isinstance(fields, list):
            return None
        txt = bytearray()
        for field in fields:
            data = field.encode('utf-8')
            if len(data) > 255 or len(txt) + len(data) + 1 > 65535:
                return None
            txt.append(len(data))
            txt.extend(data)
        return name, regtype.encode('ascii'), addr, port, bytes(txt)
    except (AttributeError, KeyError, TypeError, ValueError):
        return None


class Browser:
    def __init__(self, mux, fw):
        self.rules = routes(fw)
        self.mux = mux
        self.publisher = Publisher()
        self.stream = None
        self.buffer = bytearray()
        self.desired = {}
        self.status = None
        self.retry_at = 0
        self.last_frame = 0
        self.next_sync = 0
        self.ui_frame = None

    def show(self, status, services=()):
        frame = json.dumps(dict(status=status, services=services), separators=(',', ':'))
        if self.ui_frame != frame:
            print('SSHUTTLE_UI_BONJOUR ' + frame, flush=True)
            self.ui_frame = frame

    def report(self, status):
        if self.status != status:
            log(f"Bonjour: {status}")
            self.status = status

    def disconnect(self):
        if self.stream:
            self.stream.noread()
            self.stream.nowrite()
            self.stream = None
        self.buffer.clear()
        self.desired = {}
        self.publisher.sync({})
        self.show('unavailable')
        self.retry_at = time.monotonic() + RETRY

    def snapshot(self, line):
        try:
            frame = json.loads(line)
            if not isinstance(frame, dict) or frame.get('status') != 'ready':
                self.desired = {}
                self.show('unavailable')
                self.report('Gatekeeper catalogue is stale or unavailable.')
                return
            rows = frame['rows']
            if not isinstance(rows, list) or len(rows) > 256:
                raise ValueError()
            desired = {}
            entries = {}
            for row in rows:
                value = service(row, self.rules)
                if value:
                    name, kind = value[:2]
                    desired[(name.lower(), kind)] = value
                    entries[(name.lower(), kind)] = dict(name=row['name'], regtype=row['regtype'],
                                                         address=connection_address(row))
            self.desired = desired
            self.show('ready', [entries[key] for key in sorted(entries)])
            self.report(f'{len(desired)} services in the SSH profile routes.')
        except (ValueError, KeyError, RecursionError):
            self.desired = {}
            self.show('unavailable')
            self.report('Invalid Gatekeeper catalogue.')

    def tick(self):
        now = time.monotonic()
        if self.stream is None:
            if now < self.retry_at:
                return
            channel = self.mux.next_channel()
            if not channel:
                self.retry_at = now + RETRY
                return
            self.stream = ssnet.MuxWrapper(self.mux, channel)
            self.mux.send(channel, ssnet.CMD_TCP_CONNECT, CATALOG)
            self.last_frame = now
        for part in self.stream.buf:
            self.buffer.extend(part)
        self.stream.buf.clear()
        if (self.stream.shut_read or len(self.buffer) > MAX_SNAPSHOT
                or now - self.last_frame >= STREAM_TIMEOUT):
            self.report('Gatekeeper discovery stream unavailable; retrying.')
            self.disconnect()
            return
        while b'\n' in self.buffer:
            end = self.buffer.index(b'\n')
            self.snapshot(bytes(self.buffer[:end]))
            del self.buffer[:end + 1]
            self.last_frame = now
            self.next_sync = 0
        if now >= self.next_sync:
            self.publisher.sync(self.desired)
            self.next_sync = now + 1

    def close(self):
        try:
            if self.stream:
                self.stream.noread()
                self.stream.nowrite()
        finally:
            self.publisher.close()
