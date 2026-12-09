"""Publish DNS-SD registrations on the Mac's LocalOnly interface for this session."""
import ctypes as c
import hashlib
import select
import socket
import time

from sshuttle.helpers import log

LOCAL_ONLY = 0xffffffff  # kDNSServiceInterfaceIndexLocalOnly
SHARE_CONNECTION = 0x4000
UNIQUE = 0x20

Ref = c.c_void_p
RecordReply = c.CFUNCTYPE(None, Ref, Ref, c.c_uint32, c.c_int32, Ref)
ServiceReply = c.CFUNCTYPE(None, Ref, c.c_uint32, c.c_int32, c.c_char_p,
                           c.c_char_p, c.c_char_p, Ref)


class Publisher:
    def __init__(self):
        # On Darwin the DNS-SD API is part of libSystem.
        self.api = c.CDLL(None)
        self.connection = Ref()
        self.registrations = {}
        self.failed = set()
        self.retry_at = {}
        self.record_reply = RecordReply(self.on_record)
        self.service_reply = ServiceReply(self.on_service)
        self.check(self.api.DNSServiceCreateConnection(c.byref(self.connection)))
        self.fd = self.api.DNSServiceRefSockFD(self.connection)

    @staticmethod
    def check(code):
        if code:
            raise OSError(f"DNS-SD error {code}")

    def on_record(self, connection, record, flags, error, context):
        if error:
            self.failed.add(record)
            log(f"Bonjour address registration failed ({error}).")

    def on_service(self, service, flags, error, name, regtype, domain, context):
        if error:
            self.failed.add(service)
            log(f"Bonjour service registration failed ({error}).")

    def add(self, key, value):
        name, regtype, address, port, txt = value
        # A session alias avoids overriding a real .local host on the client LAN.
        digest = hashlib.sha256(b'\0'.join(key) + address.packed).hexdigest()[:20]
        host = f"shuttle-{digest}.local.".encode()
        record = Ref()
        self.check(self.api.DNSServiceRegisterRecord(
            self.connection, c.byref(record), UNIQUE, LOCAL_ONLY, host,
            1, 1, 4, address.packed, 0, self.record_reply, None))
        service = Ref(self.connection.value)
        try:
            self.check(self.api.DNSServiceRegister(
                c.byref(service), SHARE_CONNECTION, LOCAL_ONLY, name, regtype,
                b'local.', host, socket.htons(port), len(txt), txt,
                self.service_reply, None))
        except OSError:
            self.api.DNSServiceRemoveRecord(self.connection, record, 0)
            raise
        self.registrations[key] = (value, service, record)

    def sync(self, desired):
        now = time.monotonic()
        if select.select([self.fd], [], [], 0)[0]:
            self.check(self.api.DNSServiceProcessResult(self.connection))
        for key, (old, service, record) in list(self.registrations.items()):
            if (desired.get(key) != old or service.value in self.failed
                    or record.value in self.failed):
                if service.value in self.failed or record.value in self.failed:
                    self.retry_at[key] = now + 10
                self.api.DNSServiceRefDeallocate(service)
                self.api.DNSServiceRemoveRecord(self.connection, record, 0)
                del self.registrations[key]
        self.failed.clear()
        self.retry_at = {k: t for k, t in self.retry_at.items() if k in desired and t > now}
        for key, value in desired.items():
            if key not in self.registrations and key not in self.retry_at:
                try:
                    self.add(key, value)
                except OSError as error:
                    log(f"Bonjour registration failed: {error}")
                    self.retry_at[key] = now + 10

    def close(self):
        if self.connection:
            # Deallocating the primary reference also drops its subordinate records.
            self.api.DNSServiceRefDeallocate(self.connection)
            self.connection = Ref()
            self.registrations.clear()
