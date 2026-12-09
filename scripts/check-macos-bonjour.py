"""Run with the bundled macOS interpreter to check the Gatekeeper v1 stream."""
import json
import socket
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from sshuttle import ssnet
from sshuttle.bonjour import Browser, CATALOG, service

ROW = dict(name='Front printer', regtype='_ipp._tcp', ip='192.0.2.12',
           port=631, txt=['rp=ipp/print', 'ty=Büro'], address='ipp://192.0.2.12:631/ipp/print')
FW = SimpleNamespace(subnets_include=[(socket.AF_INET, '192.0.2.0', 24, 0, 0)],
                     auto_nets=[], subnets_exclude=[(socket.AF_INET, '192.0.2.12', 32, 443, 443)])


class GatekeeperTests(unittest.TestCase):
    def setUp(self):
        publisher = patch('sshuttle.bonjour.Publisher')
        self.published = publisher.start().return_value
        self.addCleanup(publisher.stop)
        self.mux = SimpleNamespace(channels={}, rfile=None, wfile=None,
                                   next_channel=lambda: 1, send=lambda *args: None)
        self.browser = Browser(self.mux, FW)
        self.browser.tick()
        self.addCleanup(self.browser.close)

    def send(self, data):
        self.mux.channels[1](ssnet.CMD_TCP_DATA, data)
        self.browser.tick()

    def test_fragmented_snapshot_and_withdrawal(self):
        line = json.dumps(dict(status='ready', rows=[ROW])).encode() + b'\n'
        self.send(line[:20])
        self.assertFalse(self.browser.desired)
        self.send(line[20:])
        value, = self.browser.desired.values()
        self.assertEqual(value[-1], b'\x0crp=ipp/print\x08ty=B\xc3\xbcro')
        self.send(b'{"status":"stale","rows":[]}\n')
        self.published.sync.assert_called_with({})
        self.send(line)
        self.mux.channels[1](ssnet.CMD_TCP_EOF, b'')
        self.browser.tick()
        self.assertIsNone(self.browser.stream)
        self.published.sync.assert_called_with({})

    def test_reconnect_and_timeout(self):
        self.send(b'{"status":"ready","rows":[]}\n')
        self.browser.last_frame -= 40
        self.browser.tick()
        self.assertIsNone(self.browser.stream)
        self.browser.retry_at = 0
        with patch.object(self.mux, 'send') as send:
            self.browser.tick()
            send.assert_called_with(1, ssnet.CMD_TCP_CONNECT, CATALOG)

    def test_ui_snapshot_and_addresses(self):
        def send(rows):
            self.send(json.dumps(dict(status='ready', rows=rows)).encode() + b'\n')

        with patch('builtins.print') as output:
            send([ROW, ROW | dict(name='Unrouted', ip='198.51.100.1')])
            prefix = 'SSHUTTLE_UI_BONJOUR '
            frame = output.call_args.args[0]
            self.assertTrue(frame.startswith(prefix))
            self.assertEqual(json.loads(frame[len(prefix):]), dict(status='ready', services=[
                dict(name=ROW['name'], regtype=ROW['regtype'], address=ROW['address'])]))
            send([ROW])
            self.assertEqual(output.call_count, 1)
            send([ROW | dict(address='ipp://192.0.2.12:631/new-queue')])
            self.assertIn('/new-queue', output.call_args.args[0])
            send([ROW | dict(address='ipp://unrouted.test:631/queue')])
            self.assertEqual(json.loads(self.browser.ui_frame)['services'][0]['address'],
                             'ipp://192.0.2.12:631')
            send([])
            self.assertEqual(json.loads(self.browser.ui_frame), dict(status='ready', services=[]))
            self.send(b'{"status":"stale"}\n')
            self.assertEqual(json.loads(self.browser.ui_frame), dict(status='unavailable', services=[]))

    def test_routes_and_untrusted_fields(self):
        for change in [dict(ip='192.0.3.12'), dict(port=443), dict(ip='127.0.0.1'),
                       dict(regtype='_ipp._udp'), dict(port=True), dict(txt=['x' * 256]),
                       dict(name='x' * 64), dict(name='Bad\0name'), dict(ip=None)]:
            with self.subTest(change=change):
                self.assertIsNone(service(ROW | change, self.browser.rules))
        self.send(b'not JSON\n')
        self.published.sync.assert_called_with({})


if __name__ == '__main__':
    unittest.main()
