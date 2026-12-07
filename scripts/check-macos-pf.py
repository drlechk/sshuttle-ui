"""Run with the bundled macOS Python to check the sshuttle PF rule order."""
from socket import AF_INET
import subprocess
from unittest.mock import patch

from sshuttle.methods import pf

# A VPN-reachable SSH host is excluded from a broader SSH subnet. Port-specific
# exceptions must also win, including when both rules have identical prefixes.
routes = [
    (AF_INET, 24, False, "192.0.2.0", 0, 0),
    (AF_INET, 32, True, "192.0.2.144", 0, 0),
    (AF_INET, 32, False, "192.0.2.144", 3003, 3003),
    (AF_INET, 24, True, "192.0.2.0", 443, 443),
]
with (
    patch.object(pf.pf, "add_anchors"),
    patch.object(pf.pf, "enable"),
    patch.object(pf.Generic, "add_rules") as load,
):
    pf.Method("pf").setup_firewall(12300, 0, [], AF_INET, routes, False, None, None, None)
    rules = load.call_args.args[-1].decode().splitlines()
subprocess.run(["/sbin/pfctl", "-n", "-f", "-"], input="\n".join(rules) + "\n",
               text=True, check=True)
filters = [rule for rule in rules if rule.startswith("pass out quick")]
assert filters == [
    "pass out quick route-to lo0 inet proto tcp to 192.0.2.144/32 port 3003:3003 keep state",
    "pass out quick inet proto tcp to 192.0.2.0/24 port 443:443",
    "pass out quick inet proto tcp to 192.0.2.144/32",
    "pass out quick route-to lo0 inet proto tcp to 192.0.2.0/24 keep state",
], filters
assert "pass in quick on lo0 reply-to lo0 inet proto tcp from self to 127.0.0.1 port 12300 tagged sshuttle-proxy-12300 keep state" in rules
print("PF checks passed for service-specific routing and local proxy replies.")
