"""Launcher lifecycle logs through the existing OTLP HTTP receiver.

The receiver accepts standard OTLP JSON at /v1/logs with application/json,
independently of the Worker's http/protobuf encoding. Callers supply lifecycle
metadata, never credentials or business content. Authentication stays solely in
HTTP headers; neither configuration nor headers enter logs or snapshot().
"""

from email.utils import parsedate_to_datetime
import http.client
import io
import ipaddress
import json
import logging
import os
from pathlib import Path
import queue
import re
import select
import socket
import threading
import time
from urllib.parse import urlsplit


_SERVICE = 'primerouter-worker-launcher'
_PRIVATE_NETWORKS = tuple(ipaddress.ip_network(value) for value in (
    '10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '100.64.0.0/10', 'fc00::/7',
))
_OOM_KILL = re.compile(rb'^(?:Out of memory|Memory cgroup out of memory): Killed process ([0-9]+)\b')


def _attribute(name, value):
    # OTLP AnyValue encoding, without a separate metadata validation policy.
    if isinstance(value, bool):
        encoded = {'boolValue': value}
    elif isinstance(value, int):
        encoded = {'intValue': str(value)}
    elif isinstance(value, float):
        encoded = {'doubleValue': value}
    elif isinstance(value, str):
        encoded = {'stringValue': value}
    else:
        raise TypeError('Unsupported OTLP attribute type: ' + type(value).__name__)
    return {'key': name, 'value': encoded}


class _RetryableExportError(OSError):
    def __init__(self, status, reason, retry_after):
        super().__init__(f'OTLP HTTP {status}: {reason}')
        self.retry_after = retry_after


class LifecycleTelemetry:
    def __init__(self, telemetry_config, instance_id, version, boot_id):
        self._endpoint = urlsplit(telemetry_config['endpoint'])
        self._headers = dict(telemetry_config['headers'])
        self._boot_id = boot_id
        self._queue = queue.Queue()
        self._metrics_lock = threading.Lock()
        self._metric_interval = telemetry_config["metricExportIntervalMillis"] / 1000
        self._export_timeout = telemetry_config["exportTimeoutMillis"] / 1000
        self._started = str(time.time_ns())
        self._events = {}
        self._restarts = None
        self._last_oom = None
        self._stop_exporter = threading.Event()
        self._kernel_stop_read, self._kernel_stop_write = socket.socketpair()
        self._logger = logging.Logger(_SERVICE, logging.INFO)
        handler = logging.StreamHandler()
        handler.setFormatter(logging.Formatter('%(asctime)s %(name)s %(levelname)s %(message)s'))
        self._logger.addHandler(handler)
        self._resource = {'attributes': [
            _attribute('service.name', _SERVICE),
            _attribute('service.instance.id', instance_id),
            _attribute('service.version', version),
            _attribute('host.boot.id', boot_id),
        ]}
        self._exporter = threading.Thread(target=self._export_loop, name='launcher-otlp', daemon=True)
        self._kernel = threading.Thread(target=self._kernel_loop, name='launcher-kmsg', daemon=True)
        self._exporter.start()
        self._kernel.start()

    def emit(self, stage, state, **fields):
        metadata = dict(stage=stage, state=state, launcher_pid=os.getpid(), boot_id=self._boot_id)
        metadata.update(fields)
        level = logging.ERROR if state in ('failed', 'spawn_failed', 'unavailable') or stage == 'oom' else logging.INFO
        self._logger.log(level, '%s', json.dumps(metadata, allow_nan=False))
        now = str(time.time_ns())
        record = {
            'timeUnixNano': now,
            'observedTimeUnixNano': now,
            'severityNumber': 17 if level == logging.ERROR else 9,
            'severityText': logging.getLevelName(level),
            'body': {'stringValue': f'{stage} {state}'},
            'attributes': [_attribute(name, value) for name, value in metadata.items()],
        }
        self._queue.put(('/v1/logs', {'resourceLogs': [{'resource': self._resource,
            'scopeLogs': [{'scope': {'name': 'primerouter.worker.launcher'}, 'logRecords': [record]}]}]}))
        with self._metrics_lock:
            key = (stage, state, fields.get('exit_code'), fields.get('signal'))
            self._events[key] = self._events.get(key, 0) + 1
            if stage == 'oom':
                self._last_oom = time.time()
            if 'restart_count' in fields:
                self._restarts = fields['restart_count']
        self._queue.put(('/v1/metrics', self._metric_snapshot()))

    def _metric_snapshot(self):
        with self._metrics_lock:
            now = str(time.time_ns())

            points = []
            for (event_stage, event_state, exit_code, signal), count in self._events.items():
                attrs = [_attribute('stage', event_stage), _attribute('state', event_state)]
                if exit_code is not None:
                    attrs.append(_attribute('exit_code', exit_code))
                if signal is not None:
                    attrs.append(_attribute('signal', signal))
                points.append({'attributes': attrs, 'startTimeUnixNano': self._started,
                               'timeUnixNano': now, 'asInt': str(count)})
            metrics = [{'name': 'worker.launcher.events', 'unit': '{event}',
                        'sum': {'aggregationTemporality': 2, 'isMonotonic': True, 'dataPoints': points}}]
            if self._restarts is not None:
                metrics.append({'name': 'worker.launcher.restarts', 'unit': '{restart}',
                    'sum': {'aggregationTemporality': 2, 'isMonotonic': True, 'dataPoints': [{
                        'startTimeUnixNano': self._started, 'timeUnixNano': now,
                        'asInt': str(self._restarts)}]}})
            metrics.append({'name': 'worker.launcher.collection.timestamp', 'unit': 's',
                'gauge': {'dataPoints': [{'timeUnixNano': now, 'asDouble': int(now) / 1e9}]}})
            if self._last_oom is not None:
                metrics.append({'name': 'worker.launcher.last.oom', 'unit': 's',
                    'gauge': {'dataPoints': [{'timeUnixNano': now, 'asDouble': self._last_oom}]}})
            return {'resourceMetrics': [{'resource': self._resource,
                'scopeMetrics': [{'scope': {'name': 'primerouter.worker.launcher'}, 'metrics': metrics}]}]}

    def snapshot(self):
        with self._queue.all_tasks_done:
            pending = self._queue.unfinished_tasks
        return {'pending_tasks': pending,
                'exporter_alive': self._exporter.is_alive(),
                'kernel_observer_alive': self._kernel.is_alive()}

    def close(self, timeout_seconds):
        """Stop observation and flush queued logs within the caller's timeout.

        Producers must have stopped calling emit() before close(). The sentinel
        follows queued records; join uses the supplied budget without another cap.
        Unsent tasks remain visible when a network operation outlasts that budget.
        """
        deadline = time.monotonic() + timeout_seconds
        self._kernel_stop_write.send(b'\0')
        self._kernel.join(timeout_seconds)
        self._queue.put(None)
        self._exporter.join(max(0, deadline - time.monotonic()))
        self._stop_exporter.set()
        self._kernel_stop_read.close()
        self._kernel_stop_write.close()
        if self._exporter.is_alive():
            self._logger.warning('Lifecycle OTLP flush did not finish within the caller timeout; pending tasks: %s',
                                 self.snapshot()['pending_tasks'])

    def _private_connect(self, address, timeout=socket.getdefaulttimeout(), source_address=None):
        # Keep the existing private-only boundary. Connect to the exact vetted
        # DNS result; http.client neither uses proxies nor follows redirects.
        addresses = socket.getaddrinfo(*address, type=socket.SOCK_STREAM)
        if not addresses or any(
                not any(ipaddress.ip_address(item[4][0]) in network for network in _PRIVATE_NETWORKS)
                for item in addresses):
            raise PermissionError('Collector DNS must resolve only to private addresses')
        last_error = None
        for family, kind, protocol, _, target in addresses:
            connection = socket.socket(family, kind, protocol)
            try:
                connection.settimeout(timeout)
                connection.connect(target)
                return connection
            except OSError as error:
                last_error = error
                connection.close()
        raise last_error

    def _send(self, path, packet):
        connection_type = http.client.HTTPSConnection if self._endpoint.scheme == 'https' else http.client.HTTPConnection
        connection = connection_type(self._endpoint.hostname, self._endpoint.port,
                                     timeout=self._export_timeout)
        connection._create_connection = self._private_connect
        try:
            headers = dict(self._headers, **{'Content-Type': 'application/json', 'Accept': 'application/json'})
            connection.request('POST', path, json.dumps(packet, allow_nan=False).encode(), headers)
            response = connection.getresponse()
            # OTLP specifies retries for these statuses, not for permanent errors.
            if response.status in (429, 502, 503, 504):
                raise _RetryableExportError(response.status, response.reason, response.getheader('Retry-After'))
            if response.status != 200:
                self._logger.error('OTLP Collector rejected lifecycle log: HTTP %s %s', response.status, response.reason)
                return
            result = json.loads(response.read())
            partial = result.get('partialSuccess', {})
            if partial.get('errorMessage') or int(partial.get('rejectedLogRecords', 0)) or int(partial.get('rejectedDataPoints', 0)):
                # Per OTLP, partial success must not be retried.
                self._logger.error('OTLP Collector partial success: %s', json.dumps(partial))
        finally:
            connection.close()

    def _export_loop(self):
        try:
            while not self._stop_exporter.is_set():
                try:
                    record = self._queue.get(timeout=self._metric_interval)
                except queue.Empty:
                    self._queue.put(('/v1/metrics', self._metric_snapshot()))
                    continue
                if record is None:
                    self._queue.task_done()
                    return
                # Retain this task until delivery or a permanent OTLP rejection.
                # Keep probing a recovered Collector on the existing telemetry
                # cadence while preserving any Retry-After sent by the Collector.
                delay = 1.0
                while not self._stop_exporter.is_set():
                    try:
                        self._send(*record)
                    except (OSError, http.client.HTTPException) as error:
                        self._logger.exception('Lifecycle OTLP export failed; retaining pending log')
                        retry_after = error.retry_after if isinstance(error, _RetryableExportError) else None
                        wait_seconds = delay
                        if retry_after is not None:
                            try:
                                wait_seconds = float(retry_after)
                            except ValueError:
                                wait_seconds = parsedate_to_datetime(retry_after).timestamp() - time.time()
                        if self._stop_exporter.wait(max(0, wait_seconds)):
                            return
                        delay = min(delay * 2, self._metric_interval)
                    else:
                        self._queue.task_done()
                        break
        except Exception:
            self._logger.exception('Lifecycle OTLP exporter stopped with an error')
            raise

    def _kernel_loop(self):
        descriptor = None
        try:
            descriptor = os.open('/dev/kmsg', os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
            os.lseek(descriptor, 0, os.SEEK_END)
            self.emit('kernel', 'available')
            while True:
                readable, _, _ = select.select([descriptor, self._kernel_stop_read], [], [])
                if self._kernel_stop_read in readable:
                    return
                # Standard I/O chunk size, not a log retention/truncation limit.
                raw = os.read(descriptor, io.DEFAULT_BUFFER_SIZE)
                header, message = raw.split(b';', 1)
                priority, _, _, _ = header.split(b',', 3)
                # Linux facility zero denotes the kernel, not userspace kmsg.
                if int(priority) >> 3 == 0:
                    match = _OOM_KILL.match(message)
                    if match is not None:
                        self.emit('oom', 'observed', reason='kernel_oom_kill',
                                  oom_victim_pid=int(match[1]),
                                  kernel_message=message.decode('utf-8'),
                                  system_memory=Path('/proc/meminfo').read_text())
        except (OSError, ValueError) as error:
            self._logger.exception('Kernel OOM observation unavailable')
            self.emit('kernel', 'unavailable', error_type=type(error).__name__, error=str(error))
        finally:
            if descriptor is not None:
                os.close(descriptor)
