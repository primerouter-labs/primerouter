#!/usr/bin/env python3
"""Lease reusable local compiler caches; explicit cleanup never touches releases."""
import argparse
from contextlib import contextmanager
import errno
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import time

from cargo_source_freshness import prepare as prepare_source_freshness


ROOT = Path.home() / '.primerouter/build-cache/v1'
SCHEMA = 'primerouter.build-cache.v1'
VOLUME_LABEL = 'io.primerouter.build-cache.identity'


def docker_volume(name, digest, create=False):
    found = subprocess.run(['docker', 'volume', 'ls', '--filter', 'name=^' + name + '$',
                            '--format', '{{.Name}}'], check=True, capture_output=True, text=True)
    if name not in found.stdout.splitlines():
        if not create:
            return False
        subprocess.run(['docker', 'volume', 'create', '--label', VOLUME_LABEL + '=' + digest,
                        name], check=True, stdout=subprocess.DEVNULL)
    data = json.loads(subprocess.check_output(['docker', 'volume', 'inspect', name], text=True))[0]
    if (data.get('Labels') or {}).get(VOLUME_LABEL) != digest:
        raise ValueError('Refusing a Docker volume without the expected ownership label')
    return True


def volume_name(directory):
    return 'primerouter-build-cache-v1-' + directory.name


def docker_sizes():
    rows = json.loads(subprocess.check_output(
        ['docker', 'system', 'df', '--verbose', '--format', '{{json .Volumes}}'], text=True))
    def size(value):
        match = re.fullmatch(r'([\d.]+)(B|kB|KB|MB|GB|TB)', value.strip())
        if not match:
            raise ValueError('Unrecognized Docker cache size: ' + value)
        factor = {'B': 1, 'kB': 1000, 'KB': 1000, 'MB': 1000**2, 'GB': 1000**3, 'TB': 1000**4}
        return int(float(match[1]) * factor[match[2]])
    return {row['Name']: size(row['Size']) for row in (rows or [])}


@contextmanager
def lease(path, blocking=True):
    with path.open('a+b') as stream:
        if os.name == 'nt':
            import msvcrt
            if path.stat().st_size == 0:
                stream.write(b'\0')
                stream.flush()
            stream.seek(0)
            while True:
                try:
                    msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError as error:
                    if error.errno not in (errno.EACCES, errno.EAGAIN, errno.EDEADLK):
                        raise
                    if not blocking:
                        raise BlockingIOError('cache is in use')
                    time.sleep(0.25)
        else:
            import fcntl
            fcntl.flock(stream, fcntl.LOCK_EX | (0 if blocking else fcntl.LOCK_NB))
        try:
            yield stream
        finally:
            if os.name == 'nt':
                stream.seek(0)
                msvcrt.locking(stream.fileno(), msvcrt.LK_UNLCK, 1)
            # On Unix, closing this descriptor preserves a child's inherited
            # lease. An explicit LOCK_UN would release it in both processes.


def write_json(path, value):
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(value, indent=2) + '\n')
    temporary.replace(path)


def cache_root():
    ROOT.mkdir(parents=True, exist_ok=True)
    if ROOT.is_symlink() or ROOT.resolve() != ROOT:
        raise ValueError('Cache root must be a real directory: ' + str(ROOT))
    return ROOT


def run(args):
    command = args.command
    if command[:1] == ['--']:
        command = command[1:]
    if not command:
        raise ValueError('run requires a command after --')
    builder = args.builder
    if not builder:
        builder = subprocess.check_output(['rustc', '-vV'], text=True).strip()
    identity = dict(source=args.source, kind=args.kind, target=args.target,
                    variant=args.variant, builder=builder,
                    host=platform.system() + '-' + platform.machine())
    if args.storage != 'host':
        if not args.builder:
            raise ValueError('Docker volume caches require an explicit builder image identity')
        identity['storage'] = args.storage
    image_platform = None
    if args.owner:
        if args.storage != 'docker-volume' or not re.fullmatch(r'\d+:\d+', args.owner) or not args.builder:
            raise ValueError('--owner requires docker-volume storage, a numeric UID:GID and a builder image')
        identity['owner'] = args.owner
        image_platform = subprocess.check_output(
            ['docker', 'image', 'inspect', '--format', '{{.Os}}/{{.Architecture}}', args.builder], text=True).strip()
    digest = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()[:24]
    root = cache_root()
    directory = root / digest
    # Lease files stay outside removable cache directories to avoid unlink races.
    with lease(root / (digest + '.lock')) as held:
        directory.mkdir(exist_ok=True)
        if directory.is_symlink() or directory.resolve() != directory:
            raise ValueError('Refusing a redirected cache directory')
        metadata = dict(schema=SCHEMA, identity=identity, lastUsed=time.time())
        write_json(directory / 'cache.json', metadata)
        volume = None
        if args.storage == 'docker-volume':
            volume = volume_name(directory)
            docker_volume(volume, digest, create=True)
            if args.owner:
                subprocess.run(['docker', 'run', '--rm', '--pull=never', '--network=none', '--user', '0:0',
                                '--platform', image_platform, '--mount', 'type=volume,source=' + volume + ',target=/cache',
                                '--entrypoint', '/bin/sh', args.builder, '-ec',
                                'mkdir -p /cache/target /cache/cargo-home; chown "$1" /cache /cache/target /cache/cargo-home',
                                'prepare-cache', args.owner], check=True)
        else:
            for name in ['target', 'cargo-home']:
                (directory / name).mkdir(exist_ok=True)
        freshness = None
        if not volume:
            project = Path(__file__).resolve().parent.parent
            roots = [project]
            freshness = prepare_source_freshness(project, roots, directory / 'target', directory / 'source-fingerprints.json')
        env = os.environ.copy()
        env['CARGO_TARGET_DIR'] = str(directory / 'target')
        if not volume and any('{cache-volume}' in argument for argument in command):
            raise ValueError('{cache-volume} requires --storage docker-volume')
        command = [argument.replace('{cache}', str(directory)).replace('{cache-volume}', volume or '')
                   for argument in command]
        print('Build cache: ' + str(directory), flush=True)
        try:
            # Keep the lease in the child if this supervisor is interrupted.
            options = {'pass_fds': (held.fileno(),)} if os.name != 'nt' else {}
            return subprocess.call(command, env=env, **options)
        finally:
            if freshness is not None:
                freshness.finish()
            metadata['lastUsed'] = time.time()
            write_json(directory / 'cache.json', metadata)


def registered(root):
    for directory in root.iterdir():
        if directory.is_symlink() or not directory.is_dir():
            continue
        marker = directory / 'cache.json'
        if not marker.is_file() or marker.is_symlink():
            continue
        data = json.loads(marker.read_text())
        if data.get('schema') != SCHEMA:
            continue
        expected = hashlib.sha256(json.dumps(data['identity'], sort_keys=True).encode()).hexdigest()[:24]
        if directory.name == expected:
            yield directory, data


def open_files():
    if not shutil.which('lsof'):
        raise RuntimeError('Cleanup requires lsof; refusing to guess which caches are in use')
    result = subprocess.run(['lsof', '-nP', '-Fpcftn'], capture_output=True, text=True)
    if result.returncode not in [0, 1] or not result.stdout.strip():
        raise RuntimeError('Could not inspect open files')
    files = []
    command = descriptor = kind = ''
    for line in result.stdout.splitlines():
        if line.startswith('c'):
            command = line[1:]
        elif line.startswith('f'):
            descriptor = line[1:]
        elif line.startswith('t'):
            kind = line[1:]
        elif line.startswith('n/'):
            # VirtioFS retains ordinary handles after containers exit. Active
            # bind mounts are checked separately; mapped/executable handles stay.
            if (command.startswith('com.apple.Virtualization.') and
                    re.fullmatch(r'\*?\d+', descriptor) and kind in ['REG', 'DIR']):
                continue
            files.append(line[1:])
    return files


def docker_mounts():
    if not shutil.which('docker'):
        return []
    ids = subprocess.check_output(['docker', 'ps', '-q'], text=True).split()
    if not ids:
        return []
    containers = json.loads(subprocess.check_output(['docker', 'inspect', *ids], text=True))
    return [mount['Source'] for container in containers for mount in container.get('Mounts', [])
            if mount.get('Type') == 'bind']


def clean(args):
    root = cache_root()
    groups = {}
    for directory, data in registered(root):
        identity = data['identity']
        if args.storage and identity.get('storage', 'host') != args.storage:
            continue
        slot = tuple(identity[key] for key in ['source', 'kind', 'target', 'variant', 'host']) + (identity.get('storage', 'host'),)
        groups.setdefault(slot, []).append((directory, data))
    entries_all = [entry for group in groups.values() for entry in group]
    retired = set(args.retire or [])
    unknown = retired - {directory.name for directory, _ in entries_all}
    if unknown:
        raise ValueError('Unknown registered cache identities: ' + ', '.join(sorted(unknown)))
    has_host = any(data['identity'].get('storage', 'host') == 'host' for _, data in entries_all)
    files = open_files() if args.apply and has_host else []
    mounts = docker_mounts() if args.apply and has_host else []
    volumes = docker_sizes() if any(data['identity'].get('storage') == 'docker-volume'
                                    for _, data in entries_all) else {}
    candidates = []
    sizes = {}
    for entries in groups.values():
        for directory, data in entries:
            sizes[directory] = (volumes.get(volume_name(directory), 0)
                                if data['identity'].get('storage') == 'docker-volume' else
                                int(subprocess.check_output(['du', '-sk', str(directory)], text=True).split()[0]) * 1024)
    total = sum(sizes.values())
    for entries in groups.values():
        entries.sort(key=lambda pair: pair[1]['lastUsed'], reverse=True)
        for index, (directory, data) in enumerate(entries):
            explicitly_retired = directory.name in retired
            if not explicitly_retired and index < args.keep:
                continue
            if not explicitly_retired and time.time() - data['lastUsed'] < args.days * 86400:
                continue
            candidates.append((directory, data))
    for directory, data in sorted(candidates, key=lambda pair: pair[1]['lastUsed']):
        if args.max_gib is not None and total <= args.max_gib * 1024 ** 3:
            break
        try:
            with lease(root / (directory.name + '.lock'), blocking=False):
                # Re-read after acquiring the lease: a build may have just completed.
                if json.loads((directory / 'cache.json').read_text())['lastUsed'] != data['lastUsed']:
                    continue
                if any(file == str(directory) or file.startswith(str(directory) + '/') for file in files):
                    print('In use, retained: ' + str(directory))
                    continue
                if any(mount == str(directory) or mount.startswith(str(directory) + '/') or
                       str(directory).startswith(mount.rstrip('/') + '/') for mount in mounts):
                    print('Active Docker bind mount, retained: ' + str(directory))
                    continue
                volume = volume_name(directory) if data['identity'].get('storage') == 'docker-volume' else None
                if volume and docker_volume(volume, directory.name):
                    references = subprocess.check_output(['docker', 'ps', '-aq', '--filter', 'volume=' + volume], text=True)
                    if references.strip():
                        print('Docker volume in use, retained: ' + volume)
                        continue
                print(('Removing: ' if args.apply else 'Would remove: ') + str(directory))
                if args.apply:
                    if volume and docker_volume(volume, directory.name):
                        subprocess.run(['docker', 'volume', 'rm', volume], check=True, stdout=subprocess.DEVNULL)
                    shutil.rmtree(directory)
                total -= sizes[directory]
        except BlockingIOError:
            print('Leased, retained: ' + str(directory))
    print(('Remaining' if args.apply else 'Projected remaining') + f' registered cache: {total / 1024 ** 3:.2f} GiB')
    if args.max_gib is not None and total > args.max_gib * 1024 ** 3:
        print('Budget cannot be met without removing protected/recent caches; retained them.')
    return 0


def nonnegative(value):
    parsed = int(value)
    if parsed < 0:
        raise argparse.ArgumentTypeError('must be nonnegative')
    return parsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    build = commands.add_parser('run')
    build.add_argument('--source', choices=['production', 'development'], required=True)
    build.add_argument('--kind', choices=['client', 'worker'], required=True)
    build.add_argument('--target', required=True)
    build.add_argument('--variant', default='default')
    build.add_argument('--builder', help='Immutable builder image ID; defaults to rustc -vV')
    build.add_argument('--storage', choices=['host', 'docker-volume'], default='host',
                       help='Use Linux-native Docker volume storage for container compiler outputs')
    build.add_argument('--owner', help='UID:GID for a Docker cache used by an unprivileged builder')
    build.add_argument('command', nargs=argparse.REMAINDER)
    cleanup = commands.add_parser('clean')
    cleanup.add_argument('--apply', action='store_true', help='Delete listed caches; default is dry run')
    cleanup.add_argument('--storage', choices=['host', 'docker-volume'], help='Only clean this storage backend')
    cleanup.add_argument('--keep', type=nonnegative, default=1, help='Retain newest N builders in each slot (default: 1)')
    cleanup.add_argument('--days', type=nonnegative, default=0, help='Minimum idle age (default: 0)')
    cleanup.add_argument('--retire', action='append', metavar='CACHE_ID', help='Explicitly retire a superseded cache slot; active-use protections still apply')
    cleanup.add_argument('--max-gib', type=nonnegative, help='Stop once within this soft budget; keep/age/use protections still apply')
    args = parser.parse_args()
    return run(args) if args.action == 'run' else clean(args)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (ValueError, RuntimeError, OSError) as error:
        sys.exit(str(error))
