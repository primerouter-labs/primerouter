#!/usr/bin/env python3
"""Build official unsigned native Client packages. Release keys are never accepted."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tomllib

WORKSPACE = Path(__file__).resolve().parents[2]
PRODUCTS = {'USER_CLIENT': ('primerouter-user', 'PrimeRouter', 'primerouter'),
            'PARTNER_CLIENT': ('primerouter-partner', 'PrimeRouter Partner', 'primerouter-partner')}


def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('product', choices=PRODUCTS)
    parser.add_argument('distribution', choices=['STANDALONE', 'DESKTOP'])
    parser.add_argument('target')
    parser.add_argument('output', type=Path)
    parser.add_argument('source_commit')
    parser.add_argument('--skip-frontend', action='store_true')
    args = parser.parse_args()
    target_os = 'windows' if '-pc-windows-' in args.target else 'linux' if '-unknown-linux-' in args.target else None
    arch = 'amd64' if args.target.startswith('x86_64-') else 'arm64' if args.target.startswith('aarch64-') else None
    if not target_os or not arch:
        parser.error('Unsigned nodes support native Windows/Linux x86_64/aarch64 targets')
    if len(args.source_commit) != 40 or any(c not in '0123456789abcdef' for c in args.source_commit):
        parser.error('source_commit must be the complete selected Git revision')
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, PRIMEROUTER_DISTRIBUTION=args.distribution)
    for name in list(env):
        if name.startswith(('APPLE_', 'WINDOWS_CERTIFICATE')):
            env.pop(name)
    if not args.skip_frontend:
        subprocess.run(['node', str(WORKSPACE / 'scripts/client-release/prepare-frontend.mjs'), args.product], cwd=WORKSPACE, env=env, check=True)
    prefix, app_name, cli_name = PRODUCTS[args.product]
    version = tomllib.loads((WORKSPACE / 'apps' / (prefix + '-client') / 'Cargo.toml').read_text())['package']['version']
    target_root = Path(env.get('CARGO_TARGET_DIR', WORKSPACE / 'target')).resolve()
    release = target_root / args.target / 'client-release'
    base = app_name.replace(' ', '-') + ('-CLI' if args.distribution == 'STANDALONE' else '')
    base += f'-{version}-{target_os}-' + ('x64' if arch == 'amd64' else arch)
    artifacts = []
    if args.distribution == 'STANDALONE':
        subprocess.run(['cargo', 'build', '--locked', '--profile', 'client-release', '--target', args.target,
                        '-p', prefix + '-client'], cwd=WORKSPACE, env=env, check=True)
        binary = release / (prefix + '-client' + ('.exe' if target_os == 'windows' else ''))
        payload = app_name + ' CLI.exe' if target_os == 'windows' else cli_name + '-cli'
        archive = output / (base + '.tar.gz')
        partial = archive.with_suffix('.gz.partial')
        with partial.open('wb') as raw, gzip.GzipFile(fileobj=raw, mode='wb', mtime=0) as compressed, \
                tarfile.open(fileobj=compressed, mode='w', format=tarfile.USTAR_FORMAT) as bundle:
            member = tarfile.TarInfo(payload)
            member.size, member.mode = binary.stat().st_size, 0o755
            with binary.open('rb') as stream:
                bundle.addfile(member, stream)
        partial.replace(archive)
        artifacts.append((archive, 'tar.gz', 'application/gzip'))
    else:
        formats = {'nsis': ('*.exe', '.exe', 'application/vnd.microsoft.portable-executable')} if target_os == 'windows' else {
            'deb': ('*.deb', '.deb', 'application/vnd.debian.binary-package'),
            'rpm': ('*.rpm', '.rpm', 'application/x-rpm')}
        # The outer cache lease excludes concurrent writers; these are disposable bundler outputs.
        for name in formats:
            shutil.rmtree(release / 'bundle' / name, ignore_errors=True)
        subprocess.run(['cargo', 'tauri', 'build', '--target', args.target, '--bundles', ','.join(formats),
                        '--config', json.dumps({'build': {'beforeBuildCommand': ''}}),
                        '--', '--profile', 'client-release'], cwd=WORKSPACE / 'apps' / (prefix + '-desktop'), env=env, check=True)
        for name, (pattern, extension, content_type) in formats.items():
            candidates = list((release / 'bundle' / name).glob(pattern))
            if len(candidates) != 1:
                raise ValueError('Expected one official ' + name + ' bundle: ' + str(candidates))
            archive = output / (base + extension)
            shutil.copyfile(candidates[0], archive)
            artifacts.append((archive, name, content_type))
    for archive, package_format, content_type in artifacts:
        artifact = {'schemaVersion': 'primerouter-artifact-manifest-v1', 'product': args.product,
                    'version': version, 'distributionKind': args.distribution, 'targetOs': target_os,
                    'targetArch': arch, 'packageFormat': package_format, 'fileName': archive.name,
                    'contentType': content_type, 'sizeBytes': archive.stat().st_size, 'sha256': digest(archive)}
        ready = output / (archive.name + '.ready.json')
        temporary = ready.with_suffix('.json.partial')
        temporary.write_text(json.dumps({'sourceCommit': args.source_commit, 'artifact': artifact,
                                         'archive': str(archive)}, indent=2) + '\n')
        temporary.replace(ready)
        print('PRIMEROUTER_ARTIFACT_READY=' + str(ready), flush=True)


if __name__ == '__main__':
    main()
