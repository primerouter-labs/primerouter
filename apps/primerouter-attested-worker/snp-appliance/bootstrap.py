#!/usr/bin/python3
"""Initialize the measured appliance and accept one in-memory configuration."""

from urllib.parse import urlsplit, quote
import re
import base64
import ctypes
import fcntl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import ipaddress
import json
import logging
import os
from pathlib import Path
import socket
import ssl
import struct
import subprocess
import sys
import threading
import time
import uuid

import yaml

# init-uki uses Python isolated mode, so load this measured sibling explicitly
# rather than relying on the current directory or Python's module search path.
_telemetry_spec = importlib.util.spec_from_file_location(
    'lifecycle_telemetry', Path(__file__).with_name('lifecycle_telemetry.py'))
_telemetry_module = importlib.util.module_from_spec(_telemetry_spec)
sys.modules[_telemetry_spec.name] = _telemetry_module
_telemetry_spec.loader.exec_module(_telemetry_module)
LifecycleTelemetry = _telemetry_module.LifecycleTelemetry

RUN = Path('/run/primerouter')
NETBIRD = Path('/run/netbird')
VERSION = Path('/etc/primerouter/worker-version').read_text().strip()
LOCK = threading.Lock()
STATE = {'phase': 'awaiting_configuration', 'netbirdIp': None, 'workerPort': 50052}
CONFIGURATION = threading.Event()
SECRETS = {}
LIFECYCLE_TELEMETRY = None
WORKER_PROCESS = None
WORKER_STABLE_SECONDS = 300
WORKER_MAX_RESTART_DELAY_SECONDS = 60
METRIC_EXPORT_INTERVAL_MILLIS = 60000
OTLP_EXPORT_TIMEOUT_MILLIS = 5000


def log(message):
    print('[primerouter-snp-init] ' + message, flush=True)


def lifecycle_event(stage, state, **fields):
    if LIFECYCLE_TELEMETRY is not None:
        # Only call with static reasons and numeric process/lifecycle metadata.
        try:
            LIFECYCLE_TELEMETRY.emit(stage, state, pid=os.getpid(), **fields)
        except Exception:
            # A diagnostic failure must not abandon a live Worker supervisor.
            log('Lifecycle telemetry event unavailable')


def command(args, *, env=None, timeout=30):
    result = subprocess.run(args, env=env, capture_output=True, timeout=timeout)
    if result.returncode:
        raise RuntimeError('Command failed: ' + Path(args[0]).name)
    return result.stdout


def prepare_network():
    for module in ('virtio_pci', 'virtio_net', 'virtio_blk', 'virtio_scsi', 'ahci', 'ata_piix', 'sd_mod', 'sr_mod', 'isofs',
                   'sev_guest', 'tun', 'wireguard', 'nf_tables', 'iptable_filter', 'iptable_nat',
                   'ip_set', 'ip_set_hash_net', 'xt_set', 'xt_MASQUERADE', 'nf_conntrack'):
        subprocess.run(['/sbin/modprobe', module], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    physical = [device.name for device in Path('/sys/class/net').iterdir()
                if (device / 'device').exists()]
    for interface in physical:
        command(['/sbin/ip', 'link', 'set', 'dev', interface, 'up'])
        process = subprocess.Popen(['/bin/busybox', 'udhcpc', '-f', '-t', '5', '-T', '3',
                                    '-i', interface, '-s', '/usr/local/lib/primerouter/dhcp-hook'],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for attempt in range(20):
            if (RUN / 'dhcp-address').is_file():
                return [str(ipaddress.ip_address((RUN / 'dhcp-address').read_text().strip()))]
            if process.poll() is not None:
                break
            time.sleep(1)
        process.terminate()
        process.wait(timeout=5)
    seed = RUN / 'seed'
    seed.mkdir()
    for attempt in range(30):
        for disk in sorted(Path('/dev').glob('sr*')):
            mounted = subprocess.run(['/bin/mount', '-t', 'iso9660', '-o', 'ro,nosuid,nodev,noexec',
                                      str(disk), str(seed)], capture_output=True)
            if mounted.returncode:
                continue
            try:
                if not (seed / 'network-config').is_file():
                    continue
                data = (seed / 'network-config').read_bytes()
                if len(data) > 65536:
                    raise ValueError('Network configuration exceeds limit')
                network = yaml.safe_load(data)
                if network.get('version') != 2:
                    raise ValueError('Unsupported network configuration')
                addresses = []
                for config in network.get('ethernets', {}).values():
                    mac = config.get('match', {}).get('macaddress', '').lower()
                    if not mac:
                        raise ValueError('Network device requires a MAC address match')
                    interfaces = [device.name for device in Path('/sys/class/net').iterdir()
                                  if (device / 'address').read_text().strip().lower() == mac]
                    if len(interfaces) != 1:
                        raise ValueError('Network device is not uniquely identified')
                    interface = interfaces[0]
                    command(['/sbin/ip', 'link', 'set', 'dev', interface, 'up'])
                    for address in config.get('addresses', []):
                        value = ipaddress.ip_interface(address)
                        command(['/sbin/ip', 'address', 'replace', str(value), 'dev', interface])
                        addresses.append(str(value.ip))
                    for route in config.get('routes', []):
                        target = str(ipaddress.ip_network(route['to']))
                        gateway = str(ipaddress.ip_address(route['via']))
                        command(['/sbin/ip', 'route', 'replace', target, 'via', gateway, 'dev', interface])
                    nameservers = [str(ipaddress.ip_address(value))
                                   for value in config.get('nameservers', {}).get('addresses', [])]
                    Path('/etc/resolv.conf').write_text(''.join('nameserver ' + value + '\n'
                                                              for value in nameservers))
                if not addresses:
                    raise ValueError('No static network address provided')
                return addresses
            finally:
                command(['/bin/umount', str(seed)])
        time.sleep(1)
    raise RuntimeError('NoCloud network configuration unavailable')


def snp_report(nonce):
    request = ctypes.create_string_buffer(nonce + struct.pack('<I', 0) + bytes(28))
    response = ctypes.create_string_buffer(4000)
    ioctl_request = bytearray(struct.pack('<B7xQQQ', 1, ctypes.addressof(request),
                                         ctypes.addressof(response), 0))
    with open('/dev/sev-guest', 'rb', buffering=0) as guest:
        fcntl.ioctl(guest.fileno(), 0xc0205300, ioctl_request, True)
    status, size = struct.unpack_from('<II', response.raw)
    if status or size != 1184:
        raise RuntimeError('SNP report unavailable')
    report = response.raw[32:32 + size]
    if report[80:144] != nonce:
        raise RuntimeError('SNP report challenge mismatch')
    return base64.b64encode(report).decode()


# Deployment endpoints are injected after fresh attestation, never compiled into the UKI.
# The current private Collector uses network authentication; optional headers support an
# explicitly configured Collector authenticator without persisting them in the guest.
def endpoint(value):
    if not isinstance(value, str) or not 1 <= len(value) <= 512 or any(ord(c) < 33 or ord(c) > 126 for c in value):
        raise ValueError('Invalid private endpoint')
    parsed = urlsplit(value)
    if (parsed.scheme not in ('http', 'https') or not parsed.hostname or not parsed.port
            or parsed.username is not None or parsed.password is not None
            or parsed.path not in ('', '/') or parsed.query or parsed.fragment):
        raise ValueError('Invalid private endpoint')
    return parsed


def private_address(value):
    address = ipaddress.ip_address(value)
    return any(address in ipaddress.ip_network(network) for network in (
        '10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '100.64.0.0/10', 'fc00::/7'))


def validate_telemetry(value):
    if not isinstance(value, dict) or set(value) != {'endpoint', 'protocol', 'serviceName', 'instanceId', 'logLevel', 'headers'}:
        raise ValueError('Invalid telemetry configuration')
    endpoint(value['endpoint'])
    if value['protocol'] != 'http/protobuf' or value['logLevel'] not in ('INFO', 'DEBUG', 'TRACE'):
        raise ValueError('Invalid telemetry policy')
    for name in ('serviceName', 'instanceId'):
        text = value[name]
        if not isinstance(text, str) or not re.fullmatch(r'[A-Za-z0-9._-]{1,128}', text):
            raise ValueError('Invalid telemetry identity')
    headers = value['headers']
    if (not isinstance(headers, dict) or len(headers) > 4
            or any(name.lower() not in ('authorization', 'x-api-key') or not isinstance(text, str)
                   or not 1 <= len(text) <= 1024 or any(ord(c) < 32 or ord(c) > 126 for c in text)
                   for name, text in headers.items())):
        raise ValueError('Invalid Collector authentication')


def private_endpoint_ready(value):
    parsed = endpoint(value)
    addresses = socket.getaddrinfo(parsed.hostname, parsed.port, type=socket.SOCK_STREAM)
    if not addresses or any(not private_address(item[4][0]) for item in addresses):
        raise ValueError('Endpoint must resolve only to private addresses')
    return parsed





class Receiver(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def setup(self):
        super().setup()
        self.connection.settimeout(10)

    def log_message(self, *args):
        pass

    def reply(self, status, payload):
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Connection', 'close')
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True

    def do_GET(self):
        if self.path not in ('/bootstrap/status', '/bootstrap/status?logs=1'):
            return self.reply(404, {'error': 'not_found'})
        with LOCK:
            snapshot = dict(STATE)
            if WORKER_PROCESS is not None:
                exit_code = WORKER_PROCESS.poll()
                if exit_code is not None:
                    # Do not report a dead process as running while its supervisor
                    # is waking up to record the exit and schedule its next step.
                    snapshot.update(phase='stopped' if exit_code == 0 else 'worker_exited',
                                    workerPid=None, lastExitCode=exit_code)
        recent = self.path.endswith('?logs=1')
        if recent and (not private_address(self.client_address[0]) or snapshot['phase'] == 'awaiting_configuration'):
            return self.reply(403, {'error': 'private_diagnostics_only'})
        if recent:
            snapshot['systemMemory'] = Path('/proc/meminfo').read_text()
            filesystem = os.statvfs('/')
            snapshot['rootFilesystem'] = {
                'blockSize': filesystem.f_frsize, 'blocks': filesystem.f_blocks,
                'freeBlocks': filesystem.f_bfree, 'availableBlocks': filesystem.f_bavail,
            }
            worker_pid = snapshot.get('workerPid')
            if worker_pid is not None:
                try:
                    snapshot['workerProcessStatus'] = Path(f'/proc/{worker_pid}/status').read_text()
                except FileNotFoundError:
                    snapshot['workerProcessExited'] = True
        if LIFECYCLE_TELEMETRY is not None:
            snapshot['lifecycleTelemetry'] = LIFECYCLE_TELEMETRY.snapshot()
        self.reply(200, snapshot)

    def do_POST(self):
        try:
            if self.headers.get('Transfer-Encoding') or self.headers.get('Content-Type') != 'application/json':
                return self.reply(400, {'error': 'invalid_request'})
            size = int(self.headers.get('Content-Length', '0'))
            if size <= 0:
                return self.reply(400, {'error': 'invalid_request'})
            payload = json.loads(self.rfile.read(size))
            if not isinstance(payload, dict):
                raise ValueError('Object required')
            if self.path == '/bootstrap/evidence':
                nonce = base64.b64decode(payload['nonceB64'], validate=True)
                if len(nonce) != 64 or set(payload) != {'nonceB64'}:
                    raise ValueError('Invalid challenge')
                return self.reply(200, {'reportB64': snp_report(nonce), 'workerVersion': VERSION})
            if self.path != '/bootstrap/config':
                return self.reply(404, {'error': 'not_found'})
            if set(payload) != {'workerApiKey', 'netbirdSetupKey', 'bootstrapTimeoutMillis', 'relayGrpcTarget', 'telemetry'}:
                raise ValueError('Unexpected configuration fields')
            if type(payload['bootstrapTimeoutMillis']) is not int or not 0 < payload['bootstrapTimeoutMillis'] <= 2**63 - 1:
                raise ValueError('Invalid Worker bootstrap timeout')
            endpoint(payload['relayGrpcTarget'])
            validate_telemetry(payload['telemetry'])
            api_key = payload['workerApiKey']
            setup_key = payload['netbirdSetupKey']
            if not isinstance(api_key, str) or not api_key.strip():
                raise ValueError('Invalid Worker API key')
            if not isinstance(setup_key, str):
                raise ValueError('Invalid NetBird setup key')
            uuid.UUID(setup_key)
            with LOCK:
                if STATE['phase'] != 'awaiting_configuration':
                    return self.reply(409, {'error': 'configuration_locked'})
                SECRETS.update(payload)
                STATE['phase'] = 'joining_network'
                CONFIGURATION.set()
            self.reply(202, {'phase': 'joining_network'})
        except (ValueError, KeyError, TypeError):
            self.reply(400, {'error': 'invalid_configuration'})
        except (OSError, RuntimeError):
            self.reply(503, {'error': 'evidence_unavailable'})


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 8

    # Bound preconfiguration request concurrency without keeping request bodies.
    slots = threading.BoundedSemaphore(8)

    def process_request(self, request, address):
        if not self.slots.acquire(blocking=False):
            request.close()
            return
        try:
            super().process_request(request, address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.slots.release()

    def handle_error(self, request, address):
        log('Bootstrap request failed')


def start_receiver(addresses):
    command(['/usr/bin/openssl', 'req', '-config', '/etc/primerouter/openssl-bootstrap.cnf',
             '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256',
             '-nodes', '-days', '2', '-subj', '/CN=primerouter-worker-bootstrap',
             '-addext', 'subjectAltName=' + ','.join('IP:' + value for value in addresses),
             '-keyout', str(RUN / 'bootstrap.key'), '-out', str(RUN / 'bootstrap.crt')])
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(str(RUN / 'bootstrap.crt'), str(RUN / 'bootstrap.key'))
    server = Server(('0.0.0.0', 50053), Receiver)
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    log('Awaiting one in-memory configuration on HTTPS port 50053')


def spawn_worker(environment, api_key):
    # Start the reader before writing: a real key must not be constrained by
    # either a guessed credential length or the operating system's pipe capacity.
    read_fd, write_fd = os.pipe()
    try:
        child_environment = dict(environment,
                                 PRIMEROUTER_ATTESTED_WORKER_API_KEY_FD=str(read_fd))
        try:
            worker = subprocess.Popen(['/usr/local/bin/primerouter-attested-worker'],
                                      env=child_environment, pass_fds=(read_fd,),
                                      stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                      stderr=None)
        finally:
            child_environment.clear()
    except BaseException:
        os.close(write_fd)
        raise
    finally:
        os.close(read_fd)

    def send_key():
        try:
            with os.fdopen(write_fd, 'wb') as key_pipe:
                key_pipe.write(api_key)
        except OSError as error:
            # A child that exits before consuming its pipe is handled by the
            # supervisor using the actual process exit status.
            logging.exception('Worker startup pipe closed before the key was delivered')
            lifecycle_event('worker', 'startup_key_failed', error_type=type(error).__name__,
                            error=str(error), worker_pid=worker.pid)

    writer = threading.Thread(target=send_key, name='worker-startup-key', daemon=True)
    try:
        writer.start()
    except BaseException:
        os.close(write_fd)
        worker.terminate()
        worker.wait()
        raise
    return worker


def supervise_worker(environment, api_key):
    global WORKER_PROCESS
    restart_count = 0
    consecutive_failures = 0
    while True:
        with LOCK:
            STATE.update(phase='starting_worker', workerPid=None,
                         restartCount=restart_count, restartDelaySeconds=0)
        lifecycle_event('worker', 'starting', restart_count=restart_count)
        worker = None
        started_at = time.monotonic()
        try:
            worker = spawn_worker(environment, api_key)
        except (OSError, RuntimeError, subprocess.SubprocessError) as error:
            logging.exception('Worker process could not be started')
            lifecycle_event('worker', 'spawn_failed', reason='spawn_failed',
                            restart_count=restart_count, error_type=type(error).__name__,
                            error=str(error))
            log('Worker spawn failed; scheduling subprocess restart')
            uptime = 0
        else:
            started_at = time.monotonic()
            with LOCK:
                WORKER_PROCESS = worker
                STATE['workerPid'] = worker.pid
            lifecycle_event('worker', 'spawned', worker_pid=worker.pid,
                            restart_count=restart_count)
            while worker.poll() is None:
                # Readiness only describes status; it never gates service or
                # lifecycle telemetry and does not change Worker startup policy.
                ready = False
                try:
                    with socket.create_connection(('127.0.0.1', 50052), timeout=1):
                        ready = True
                except OSError:
                    pass
                with LOCK:
                    if worker.poll() is None:
                        STATE['phase'] = 'running' if ready else 'starting_worker'
                try:
                    worker.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    continue
            exit_code = worker.wait()
            uptime = time.monotonic() - started_at
            with LOCK:
                WORKER_PROCESS = None
                STATE.update(phase='stopped' if exit_code == 0 else 'worker_exited',
                             workerPid=None, lastExitCode=exit_code,
                             lastWorkerUptimeSeconds=uptime)
            lifecycle_event('worker', 'exited', worker_pid=worker.pid,
                            exit_code=exit_code, signal=-exit_code if exit_code < 0 else 0,
                            uptime_seconds=uptime, restart_count=restart_count)
            if exit_code == 0:
                # Zero is reserved for the Worker's formal STOP/retirement.
                # Keep PID 1, NetBird, diagnostics and telemetry alive, without
                # restarting the Worker or accepting another configuration.
                api_key = b''
                environment.clear()
                lifecycle_event('worker', 'stopped', reason='lifecycle_stop',
                                worker_pid=worker.pid, exit_code=0,
                                uptime_seconds=uptime, restart_count=restart_count)
                log('Worker lifecycle stopped; appliance remains available for diagnostics')
                while True:
                    time.sleep(30)
            log('Worker exited unexpectedly; scheduling subprocess restart')
        if uptime >= WORKER_STABLE_SECONDS:
            consecutive_failures = 0
        consecutive_failures += 1
        restart_count += 1
        delay = min(2 ** min(consecutive_failures - 1, 6),
                    WORKER_MAX_RESTART_DELAY_SECONDS)
        with LOCK:
            STATE.update(phase='worker_backoff', restartCount=restart_count,
                         restartDelaySeconds=delay)
        fields = {'restart_count': restart_count, 'restart_delay_seconds': delay}
        if worker is not None:
            fields.update(worker_pid=worker.pid, exit_code=worker.returncode,
                          uptime_seconds=uptime)
        lifecycle_event('worker', 'backoff', reason='unexpected_exit' if worker else 'spawn_failed',
                        **fields)
        time.sleep(delay)


def start_runtime():
    global LIFECYCLE_TELEMETRY
    CONFIGURATION.wait()
    telemetry = SECRETS.pop('telemetry')
    # Keep a separate parent exporter configuration. Clearing the one-shot
    # injection dictionary must not remove the launcher's independent outlet.
    parent_telemetry = dict(telemetry, headers=dict(telemetry['headers']),
                            metricExportIntervalMillis=METRIC_EXPORT_INTERVAL_MILLIS,
                            exportTimeoutMillis=OTLP_EXPORT_TIMEOUT_MILLIS)
    boot_id = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
    LIFECYCLE_TELEMETRY = LifecycleTelemetry(parent_telemetry, telemetry['instanceId'],
                                            VERSION, boot_id)
    lifecycle_event('bootstrap', 'starting')
    NETBIRD.mkdir(mode=0o700)
    config = NETBIRD / 'default.json'
    config.write_text(json.dumps({'ServerSSHAllowed': False, 'RemoteJobsAllowed': False,
                                 'EnableSSHRoot': False, 'EnableSFTP': False,
                                 'EnableSSHLocalPortForwarding': False, 'EnableSSHRemotePortForwarding': False}))
    config.chmod(0o600)
    base = ['/usr/bin/netbird', '--config', str(config),
            '--daemon-addr', 'unix:///run/netbird/service.sock', '--log-file', '/dev/null']
    subprocess.Popen(base + ['service', 'run', '--disable-profiles'],
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Do not inherit operator OTLP/proxy/resource settings into the measured process.
    environment = {name: os.environ[name] for name in ('PATH',) if name in os.environ}
    environment['NB_SETUP_KEY'] = SECRETS.pop('netbirdSetupKey')
    while True:
        try:
            command(base + ['up', '--allow-server-ssh=false', '--allow-remote-jobs=false'],
                    env=environment, timeout=90)
            status = json.loads(command(base + ['status', '--json']))
            address = status.get('netbirdIp', '').split('/')[0]
            ipaddress.ip_address(address)
            relay = private_endpoint_ready(SECRETS['relayGrpcTarget'])
            with socket.create_connection((relay.hostname, relay.port), timeout=5):
                pass
            break
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            log('Waiting for NetBird and Relay connectivity')
            time.sleep(5)
    # Worker restarts reuse the existing joined daemon, never its setup key.
    environment.pop('NB_SETUP_KEY', None)
    with LOCK:
        STATE.update(phase='starting_worker', netbirdIp=address)
    api_key = SECRETS.pop('workerApiKey').encode('utf-8')
    environment.update(PRIMEROUTER_WORKER_BOOTSTRAP_TIMEOUT_MS=str(SECRETS.pop('bootstrapTimeoutMillis')),
                       PRIMEROUTER_RELAY_GRPC_TARGET=SECRETS.pop('relayGrpcTarget'),
                       PRIMEROUTER_SEV_SNP_VMPL='0',
                       SSL_CERT_FILE='/etc/ssl/certs/ca-certificates.crt')
    # Collector DNS and availability must never gate model service startup. The
    # exporter enforces private-only DNS on each connection and retries independently.
    environment.update(OTEL_EXPORTER_OTLP_ENDPOINT=telemetry['endpoint'],
                       OTEL_EXPORTER_OTLP_PROTOCOL=telemetry['protocol'],
                       OTEL_SERVICE_NAME=telemetry['serviceName'],
                       PRIMEROUTER_TELEMETRY_INSTANCE_ID=telemetry['instanceId'],
                       PRIMEROUTER_LOG_LEVEL=telemetry['logLevel'],
                       PRIMEROUTER_TELEMETRY_PRIVATE_ONLY='true',
                       OTEL_EXPORTER_OTLP_HEADERS=','.join(name + '=' + quote(value, safe='') for name, value in telemetry['headers'].items()),
                       OTEL_TRACES_EXPORTER='otlp', OTEL_LOGS_EXPORTER='otlp', OTEL_METRICS_EXPORTER='otlp',
                       OTEL_EXPORTER_OTLP_TIMEOUT=str(OTLP_EXPORT_TIMEOUT_MILLIS), OTEL_BSP_MAX_QUEUE_SIZE='2048',
                       OTEL_BSP_MAX_EXPORT_BATCH_SIZE='256', OTEL_BSP_SCHEDULE_DELAY='5000',
                       OTEL_BLRP_MAX_QUEUE_SIZE='2048', OTEL_BLRP_MAX_EXPORT_BATCH_SIZE='256',
                       OTEL_BLRP_SCHEDULE_DELAY='1000', OTEL_METRIC_EXPORT_INTERVAL=str(METRIC_EXPORT_INTERVAL_MILLIS))
    telemetry.clear()
    supervise_worker(environment, api_key)


def main():
    os.umask(0o077)
    RUN.mkdir(mode=0o700, exist_ok=True)
    command(['/sbin/ip', 'link', 'set', 'lo', 'up'])
    log('Initializing measured appliance networking')
    addresses = prepare_network()
    log('Appliance network ready')
    start_receiver(addresses)
    start_runtime()


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        logging.exception('Appliance startup failed')
        with LOCK:
            STATE['phase'] = 'failed'
        lifecycle_event('bootstrap', 'failed', reason='startup_failed',
                        error_type=type(error).__name__, error=str(error))
        log('Appliance startup failed; credentials are not persisted')
        while True:
            time.sleep(30)
