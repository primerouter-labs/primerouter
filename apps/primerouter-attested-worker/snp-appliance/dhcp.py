#!/usr/bin/python3
"""Apply only validated network data received by the measured DHCP client."""
import ipaddress
import os
from pathlib import Path
import subprocess
import sys

event = sys.argv[1]
interface = os.environ['interface']
if event not in ('bound', 'renew'):
    raise SystemExit(0)
address = ipaddress.IPv4Address(os.environ['ip'])
prefix = ipaddress.IPv4Network('0.0.0.0/' + os.environ['subnet']).prefixlen
subprocess.run(['/sbin/ip', 'address', 'replace', str(address) + '/' + str(prefix),
                'dev', interface], check=True)
routers = os.environ.get('router', '').split()
if routers:
    gateway = str(ipaddress.IPv4Address(routers[0]))
    subprocess.run(['/sbin/ip', 'route', 'replace', 'default', 'via', gateway,
                    'dev', interface], check=True)
if not Path('/run/netbird/service.sock').exists():
    servers = [str(ipaddress.IPv4Address(value)) for value in os.environ.get('dns', '').split()]
    Path('/etc/resolv.conf').write_text(''.join('nameserver ' + value + '\n' for value in servers))
Path('/run/primerouter/dhcp-address').write_text(str(address))
