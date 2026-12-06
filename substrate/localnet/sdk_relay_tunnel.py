"""Rehearse Silt's two reverse SSH forwards with an unrouted origin and no host ports."""
import argparse
import json
import secrets
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

ECHO = """
import socketserver, threading, time
class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        data = self.request.recv(32)
        self.request.sendall(str(self.server.server_address[1]).encode() + b':' + data)
for port in (443, 30333):
    server = socketserver.ThreadingTCPServer(('127.0.0.1', port), Echo)
    threading.Thread(target=server.serve_forever, daemon=True).start()
while True: time.sleep(600)
"""
PROBE = """
import json, secrets, socket
result = {}
for port in (443, 30333):
    probe = secrets.token_hex(8).encode()
    try:
        with socket.create_connection(('relay', port), timeout=3) as conn:
            conn.sendall(probe)
            expect = str(port).encode() + b':' + probe
            data = b''
            while len(data) < len(expect):
                more = conn.recv(64)
                if not more: break
                data += more
            result[str(port)] = data == expect
    except OSError: result[str(port)] = False
print(json.dumps(result))
"""


def command(*args, timeout=30):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=True, timeout=timeout).stdout.strip()


def test(home, ssh_image, proxy_image):
    name = 'silt-relay-rehearsal-' + secrets.token_hex(5)
    ssh_image, proxy_image = (command('docker', 'image', 'inspect', '--format', '{{.Id}}', image)
                              for image in (ssh_image, proxy_image))
    server, client = home / 'server', home / 'client'
    for folder in (server, client):
        folder.mkdir(mode=0o700)
        command('ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', str(folder / 'key'))
    (server / 'authorized').write_text((client / 'key.pub').read_text())
    (client / 'known_hosts').write_text('[relay]:2222 ' + (server / 'key.pub').read_text())
    (server / 'sshd_config').write_text(
        'Port 2222\nHostKey /fixture/key\nAuthorizedKeysFile /fixture/authorized\n'
        'UsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n'
        'PermitRootLogin prohibit-password\nStrictModes no\nAllowTcpForwarding remote\n'
        'PermitListen 127.0.0.1:18443 127.0.0.1:13033\nGatewayPorts no\nMaxSessions 0\n'
        'PidFile /tmp/sshd.pid\n')
    config = ROOT / 'packages/mainnet'
    with ExitStack() as cleanup:
        command('docker', 'network', 'create', '--internal', name)
        cleanup.callback(command, 'docker', 'network', 'rm', name)
        command('docker', 'volume', 'create', name)
        cleanup.callback(command, 'docker', 'volume', 'rm', name)

        def start(role, args):
            container = name + '-' + role
            command('docker', 'run', '-d', '--pull=never', '--name', container, *args)
            cleanup.callback(command, 'docker', 'rm', '-f', container)
            return container

        home_node = start('private', ['--network', 'none', ssh_image, 'python3', '-c', ECHO])
        sockets = ['-v', name + ':/run/silt-link']
        start('home-gateway', ['--network', 'container:' + home_node, *sockets,
              '-v', f'{config}/relay-home.cfg:/local.cfg:ro', proxy_image, 'haproxy', '-db', '-f', '/local.cfg'])
        relay = start('edge', ['--network', name, '--network-alias', 'relay', '-v', f'{server}:/fixture:ro',
                      ssh_image, 'sh', '-ec', 'mkdir -p /run/sshd && exec /usr/sbin/sshd -eD -f /fixture/sshd_config'])
        start('public-gateway', ['--network', 'container:' + relay, '-v',
              f'{config}/relay-public.cfg:/local.cfg:ro', proxy_image, 'haproxy', '-db', '-f', '/local.cfg'])
        witness = start('witness', ['--network', name, ssh_image, 'sleep', '600'])
        tunnel = start('tunnel', ['--network', name, *sockets, '-v', f'{client}:/fixture:ro', ssh_image,
             'ssh', '-nNT', '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes', '-o',
             'UserKnownHostsFile=/fixture/known_hosts', '-o', 'ExitOnForwardFailure=yes', '-o',
             'ConnectionAttempts=5', '-i', '/fixture/key', '-p', '2222', '-R',
             '127.0.0.1:13033:/run/silt-link/peer.sock', '-R', '127.0.0.1:18443:/run/silt-link/rpc.sock',
             'root@relay'])

        def verify(expected):
            end = time.monotonic() + 12
            while time.monotonic() < end:
                result = json.loads(command('docker', 'exec', witness, 'python3', '-c', PROBE))
                if result == {'443': expected, '30333': expected}:
                    return result
                time.sleep(.2)
            raise RuntimeError(f'expected both forwards={expected}, got {result}; '
                               + command('docker', 'logs', tunnel))

        before = verify(True)
        command('docker', 'stop', '-t', '2', tunnel)
        stopped = verify(False)
        unrouted = json.loads(command('docker', 'exec', home_node, 'python3', '-c',
            'import socket,errno,json;print(json.dumps([socket.socket(af).connect_ex((host,443)) == errno.ENETUNREACH '
            'for af,host in [(socket.AF_INET,"192.0.2.1"),(socket.AF_INET6,"2001:db8::1")]]))'))
        if unrouted != [True, True]:
            raise RuntimeError('private origin unexpectedly has a route')
        command('docker', 'start', tunnel)
        recovered = verify(True)
        return {'scope': 'One Docker host, test keys, byte-echo services, no host ports',
                'respondedBefore': before, 'respondedWithTunnelOffline': stopped, 'respondedAfterReconnect': recovered,
                'offlinePrivateOriginIPv4AndIPv6Unreachable': unrouted}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--ssh-image', default='silt-test:relay-ssh-local')
    parser.add_argument('--proxy-image', default='silt-test:transport')
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        report = test(Path(directory), args.ssh_image, args.proxy_image)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print('Both relay streams passed, closed on SSH disconnect, and recovered.')
