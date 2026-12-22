"""Content freshness for local crates sharing a Cargo target across checkouts.

Callers hold their existing cache lease through prepare, build and finish. Only
Cargo fingerprint metadata is invalidated; binaries and dependency caches remain.
"""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys


SCHEMA = 1


def source_packages(project, roots):
    files = set()
    for root in roots:
        paths = subprocess.check_output(['git', '-C', str(root), 'ls-files', '-z',
                                         '--cached', '--others', '--exclude-standard', '--', '.'])
        prefix = root.relative_to(project)
        files.update(prefix / Path(path.decode()) for path in paths.split(b'\0') if path)
    files = sorted(files)
    packages = {}
    for relative in files:
        if relative.name != 'Cargo.toml':
            continue
        path = project / relative
        if not path.is_file():
            continue
        section = re.search(r'(?ms)^\[package\]\s*(.*?)(?=^\[|\Z)', path.read_text())
        name = re.search(r'(?m)^name\s*=\s*"([^"\n]+)"', section[1]) if section else None
        if name:
            packages[relative.parent] = {'name': name[1], 'hash': hashlib.sha256()}
    common = hashlib.sha256()
    for relative in files:
        path = project / relative
        if not path.is_file():
            continue
        owner = next((parent for parent in relative.parents if parent in packages), None)
        if owner is not None:
            digest = packages[owner]['hash']
        elif any(relative == root.relative_to(project) / name for root in roots for name in ('Cargo.toml', 'Cargo.lock')) or any(
                relative.is_relative_to(root.relative_to(project) / directory) for root in roots for directory in ('resources', 'scripts')):
            digest = common
        else:
            continue
        digest.update(str(relative).encode())
        digest.update(b'\0')
        digest.update(path.read_bytes())
        digest.update(b'\0')
    shared = common.digest()
    result = {}
    for relative, package in packages.items():
        package['hash'].update(shared)
        result[str(relative)] = {'name': package['name'], 'sha256': package['hash'].hexdigest()}
    return result


def fingerprint_directories(target):
    if not target.is_dir():
        return []
    result = []
    for first in target.iterdir():
        if not first.is_dir():
            continue
        if (first / '.fingerprint').is_dir():
            result.append(first / '.fingerprint')
        else:
            # Explicit target triples put the profile one directory deeper.
            result.extend(second / '.fingerprint' for second in first.iterdir()
                          if second.is_dir() and (second / '.fingerprint').is_dir())
    return result


def artifact_stamps(target, names):
    result = {name: {} for name in names}
    for directory in fingerprint_directories(target):
        for unit in directory.iterdir():
            name, separator, suffix = unit.name.rpartition('-')
            if name not in result or not separator or not re.fullmatch(r'[0-9a-f]{16}', suffix):
                continue
            stamp = unit / 'invoked.timestamp'
            if stamp.is_file():
                result[name][str(unit.relative_to(target))] = stamp.stat().st_mtime_ns
    return result


class PreparedSources:
    def __init__(self, state_path, target, packages):
        self.state_path, self.target, self.packages = state_path, target, packages

    def finish(self):
        names = {package['name'] for package in self.packages.values()}
        state = {'schema': SCHEMA, 'packages': self.packages,
                 'artifacts': artifact_stamps(self.target, names)}
        self.state_path.parent.mkdir(parents=True, exist_ok=True)
        temporary = self.state_path.with_suffix('.tmp')
        temporary.write_text(json.dumps(state, sort_keys=True) + '\n')
        temporary.replace(self.state_path)


def prepare(project, roots, target, state_path):
    packages = source_packages(project, roots)
    previous = json.loads(state_path.read_text()) if state_path.is_file() else {}
    old = previous.get('packages', {}) if previous.get('schema') == SCHEMA else {}
    names = {package['name'] for package in [*packages.values(), *old.values()]}
    stamps = artifact_stamps(target, names)
    changed = set()
    for path in packages.keys() | old.keys():
        current, earlier = packages.get(path), old.get(path)
        name = (current or earlier)['name']
        # A legacy entry point can replace artifacts without updating this state.
        # Actual compiler invocation stamps detect that producer change as well.
        if current != earlier or stamps.get(name) != previous.get('artifacts', {}).get(name):
            changed.add(name)
            if earlier:
                changed.add(earlier['name'])
    units = []
    for directory in fingerprint_directories(target):
        for unit in directory.iterdir():
            name, _, suffix = unit.name.rpartition('-')
            if unit.is_dir() and name in changed and re.fullmatch(r'[0-9a-f]{16}', suffix):
                units.append(unit)
    if units:
        print('Refreshing Cargo source fingerprints: ' + ', '.join(sorted({unit.name.rpartition('-')[0] for unit in units})), file=sys.stderr, flush=True)
        for unit in units:
            shutil.rmtree(unit)
    prepared = PreparedSources(state_path, target, packages)
    prepared.finish()
    return prepared
