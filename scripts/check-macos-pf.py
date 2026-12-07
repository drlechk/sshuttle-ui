"""Run with the bundled macOS Python to check the sshuttle PF rule order."""
from socket import AF_INET
from unittest.mock import patch

from sshuttle.methods import pf

# A VPN-reachable SSH host is excluded from a broader SSH subnet. Port-specific
# exceptions must also win, including when both rules have identical prefixes.
routes = [
    (AF_INET, 24, False, "192.0.2.0", 0, 0),
    (AF_INET, 32, True, "192.0.2.144", 0, 0),
    (AF_INET, 24, True, "192.0.2.0", 443, 443),
]
with (
    patch.object(pf.pf, "add_anchors"),
    patch.object(pf.pf, "enable"),
    patch.object(pf.Generic, "add_rules") as load,
):
    pf.Method("pf").setup_firewall(12300, 0, [], AF_INET, routes, False, None, None, None)
    rules = load.call_args.args[-1].decode().splitlines()
filters = [rule for rule in rules if rule.startswith("pass out quick")]
assert filters == [
    "pass out quick inet proto tcp to 192.0.2.0/24 port 443:443",
    "pass out quick inet proto tcp to 192.0.2.144/32",
    "pass out quick route-to lo0 inet proto tcp to 192.0.2.0/24 keep state",
], filters
print("PF checks passed: host and port exclusions precede subnet redirection.")
