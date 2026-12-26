#!/usr/bin/env python3
"""Build official unsigned PrimeRouter client packages and OCI binaries.

Self-contained public CI entry point for standalone PrimeRouter checkouts.
Signing keys are never accepted or loaded here; release signatures are
applied offline after independent digest and Git tree verification.
"""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import time
import tomllib
import urllib.parse
import urllib.request
import zipfile

WORKSPACE = Path(__file__).resolve().parents[2]
PRODUCTS = {
    'USER_CLIENT': ('primerouter-user', 'PrimeRouter', 'primerouter'),
    'PARTNER_CLIENT': ('primerouter-partner', 'PrimeRouter Partner', 'primerouter-partner'),
}
TARGETS = {
    'x86_64-pc-windows-msvc': ('windows', 'amd64'),
    'aarch64-pc-windows-msvc': ('windows', 'arm64'),
    'x86_64-unknown-linux-gnu': ('linux', 'amd64'),
    'aarch64-unknown-linux-gnu': ('linux', 'arm64'),
}
DESKTOP_FORMATS = {'windows': ('nsis',), 'linux': ('deb', 'rpm')}
CONTENT_TYPES = {
    'tar.gz': 'application/gzip',
    'deb': 'application/vnd.debian.binary-package',
    'rpm': 'application/x-rpm',
    'nsis': 'application/vnd.microsoft.portable-executable',
}
EXTENSIONS = {'deb': '.deb', 'rpm': '.rpm', 'nsis': '.exe'}

TAURI_VERSION = '2.6.2'
TAURI_RELEASE_BASE = f'https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v{TAURI_VERSION}/'
TAURI_BINARIES = {
    'x86_64-pc-windows-msvc': (
        'cargo-tauri-x86_64-pc-windows-msvc.zip',
        'e950f1f94b72342c5f7516c7831c70b7e6719af9e916ceacb1eb9c53a7735d1a',
    ),
    'x86_64-unknown-linux-gnu': (
        'cargo-tauri-x86_64-unknown-linux-gnu.tgz',
        'dba3f181cfa1d419b45a37a5d0ddcf361652661b07d27be1819977be6610703a',
    ),
}
WINDOWS_BUNDLE_TOOLS = {
    'nsis-3.zip': (
        'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3/nsis-3.zip',
        '1bb9fc85ee5b220d3869325dbb9d191dfe6537070f641c30fbb275c97051fd0c',
    ),
    'nsis_tauri_utils.dll': (
        'https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.5.1/nsis_tauri_utils.dll',
        '3697d11bdbe1e34daa26b1e89d84276d9ff28148906943d0fe888354c3b13620',
    ),
}
JOM_PACKAGE = (
    'jom_1_1_4.zip',
    'https://download.qt.io/official_releases/jom/jom_1_1_4.zip',
    'd533c1ef49214229681e90196ed2094691e8c4a0a0bef0b2c901debcb562682b',
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def save_json(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + '.tmp')
    tmp.write_text(json.dumps(value, indent=2) + '\n', encoding='utf-8')
    tmp.replace(path)


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding='utf-8'))


def run(command: list, cwd: Path, env: dict) -> None:
    cmd = [str(part) for part in command]
    print('Running:', subprocess.list2cmdline(cmd), flush=True)
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def git_identity() -> tuple[str, str]:
    commit = subprocess.check_output(
        ['git', '-C', str(WORKSPACE), 'rev-parse', 'HEAD'], text=True
    ).strip()
    tree = subprocess.check_output(
        ['git', '-C', str(WORKSPACE), 'rev-parse', 'HEAD^{tree}'], text=True
    ).strip()
    if not re.fullmatch(r'[0-9a-f]{40}', commit) or not re.fullmatch(r'[0-9a-f]{40}', tree):
        raise ValueError(f'Invalid Git identity: commit={commit} tree={tree}')
    return commit, tree


def download_verified(url: str, path: Path, expected_sha256: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file() and sha256_file(path) == expected_sha256:
        return path
    partial = path.with_suffix(path.suffix + '.partial')
    try:
        if shutil.which('curl'):
            subprocess.run(
                ['curl', '-fsSL', '--retry', '3', '--connect-timeout', '20', '--max-time', '300', url, '-o', str(partial)],
                check=True,
            )
        else:
            with urllib.request.urlopen(url, timeout=300) as response, partial.open('wb') as out:
                shutil.copyfileobj(response, out)
        actual = sha256_file(partial)
        if actual != expected_sha256:
            raise ValueError(f'Downloaded digest mismatch for {url}: got {actual}, expected {expected_sha256}')
        partial.replace(path)
    finally:
        partial.unlink(missing_ok=True)
    return path


def clean_env(base_env: dict, distribution: str) -> dict:
    env = dict(base_env)
    for key in list(env):
        if key.startswith(('APPLE_', 'WINDOWS_CERTIFICATE', 'TAURI_SIGNING_PRIVATE_KEY')):
            env.pop(key)
    env['COPYFILE_DISABLE'] = '1'
    env['CI'] = 'true'
    env['PYTHONUTF8'] = '1'
    env['PRIMEROUTER_DISTRIBUTION'] = distribution
    env.setdefault('CARGO_BUILD_JOBS', str(os.cpu_count() or 1))
    return env


def ensure_tauri_cli(tools_dir: Path, host: str) -> Path:
    if host not in TAURI_BINARIES:
        raise ValueError(f'Unsupported Tauri CLI host: {host}')
    install_dir = tools_dir.resolve() / 'tauri' / TAURI_VERSION / host
    binary = install_dir / 'bin' / ('cargo-tauri.exe' if 'windows' in host else 'cargo-tauri')
    if binary.is_file():
        version = subprocess.check_output([str(binary), 'tauri', '--version'], text=True).strip()
        if version == f'tauri-cli {TAURI_VERSION}':
            return binary.parent
    archive_name, expected_sha = TAURI_BINARIES[host]
    archive = download_verified(TAURI_RELEASE_BASE + archive_name, install_dir / archive_name, expected_sha)
    binary.parent.mkdir(parents=True, exist_ok=True)
    if archive.name.endswith('.zip'):
        with zipfile.ZipFile(archive) as zf:
            for member in zf.infolist():
                if not member.is_dir() and Path(member.filename).name == 'cargo-tauri.exe':
                    binary.write_bytes(zf.read(member))
    else:
        with tarfile.open(archive) as tf:
            for member in tf:
                if not member.isfile():
                    continue
                target = binary.parent / Path(member.name).name
                target.write_bytes(tf.extractfile(member).read())
                target.chmod(member.mode & 0o777)
    if not binary.is_file():
        raise ValueError(f'Tauri CLI archive did not provide {binary.name}')
    version = subprocess.check_output([str(binary), 'tauri', '--version'], text=True).strip()
    if version != f'tauri-cli {TAURI_VERSION}':
        raise ValueError(f'Unexpected Tauri CLI version: {version}')
    return binary.parent


def prepare_windows_bundle_tools(directory: Path) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    for name, (url, expected_sha) in WINDOWS_BUNDLE_TOOLS.items():
        download_verified(url, directory / name, expected_sha)


def install_windows_bundle_tools(tools_dir: Path, destination: Path) -> None:
    nsis_cache = tools_dir / 'nsis'
    prepare_windows_bundle_tools(nsis_cache)
    destination.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(nsis_cache / 'nsis-3.zip') as zf:
        for name in zf.namelist():
            relative = Path(name).relative_to('nsis-3.08')
            if name.endswith('/'):
                continue
            target = destination / 'NSIS' / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(zf.read(name))
    plugin = (nsis_cache / 'nsis_tauri_utils.dll').read_bytes()
    for rel in ('Plugins/x86-unicode/nsis_tauri_utils.dll', 'Plugins/x86-unicode/additional/nsis_tauri_utils.dll'):
        target = destination / 'NSIS' / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(plugin)


def find_vs2022() -> Path:
    vswhere = Path(r'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe')
    if vswhere.is_file():
        found = subprocess.check_output(
            [
                str(vswhere),
                '-latest',
                '-products',
                '*',
                '-requires',
                'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
                '-property',
                'installationPath',
            ],
            text=True,
        ).strip()
        if found and (Path(found) / 'Common7/Tools/VsDevCmd.bat').is_file():
            return Path(found)
    for edition in ('Enterprise', 'Professional', 'Community', 'BuildTools'):
        candidate = Path(r'C:\Program Files\Microsoft Visual Studio\2022') / edition
        if (candidate / 'Common7/Tools/VsDevCmd.bat').is_file():
            return candidate
    raise RuntimeError('Visual Studio 2022 installation with MSVC x64 tools not found')


def load_vs_dev_env(vs_dir: Path, base_env: dict, arch: str, *, full: bool = False) -> dict:
    developer = vs_dir / 'Common7/Tools/VsDevCmd.bat'
    command = f'cmd.exe /d /u /s /c ""{developer}" -no_logo -arch={arch} -host_arch=amd64 >nul && set"'
    output = subprocess.check_output(command, env=base_env, text=True, encoding='utf-16le')
    if full:
        result = {k.upper(): v for k, v in base_env.items()}
        for line in output.splitlines():
            name, sep, value = line.partition('=')
            if sep and name:
                result[name.upper()] = value
        return result
    env = dict(base_env)
    selected = {
        'path', 'include', 'lib', 'libpath', 'vsinstalldir', 'vcinstalldir',
        'vctoolsinstalldir', 'windowssdkdir', 'windowssdkversion', 'universalcrtsdkdir',
        'ucrtversion', 'vscmd_arg_tgt_arch', 'vscmd_arg_host_arch',
    }
    for line in output.splitlines():
        name, sep, value = line.partition('=')
        if sep and name.lower() in selected:
            env[name.upper() if name.lower() == 'path' else name] = value
    return env


def windows_host_environment(base_env: dict) -> tuple[dict, Path]:
    env = dict(base_env)
    vs_dir = find_vs2022()
    # Keep Strawberry Perl ahead of Git/MSYS /usr/bin/perl for OpenSSL Configure.
    extra = [
        vs_dir / 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin',
        Path(r'C:\Strawberry\perl\bin'),
        Path(r'C:\Program Files\NASM'),
        Path(r'C:\Program Files\LLVM\bin'),
    ]
    prepend = [str(p) for p in extra if p.is_dir()]
    if prepend:
        env['PATH'] = os.pathsep.join(prepend) + os.pathsep + env.get('PATH', '')
    env = load_vs_dev_env(vs_dir, env, 'amd64', full=False)
    env['CMAKE_GENERATOR'] = 'Visual Studio 17 2022'
    env['CMAKE_GENERATOR_INSTANCE'] = str(vs_dir)
    return env, vs_dir


def ensure_jom(tools_dir: Path) -> Path:
    jom_dir = tools_dir.resolve() / 'jom'
    binary = jom_dir / 'jom.exe'
    if binary.is_file():
        return binary
    filename, url, expected_sha = JOM_PACKAGE
    archive = download_verified(url, jom_dir / filename, expected_sha)
    with zipfile.ZipFile(archive) as zf:
        member = next(name for name in zf.namelist() if Path(name).name == 'jom.exe')
        binary.write_bytes(zf.read(member))
    return binary


def prepare_windows_openssl(work_dir: Path, tools_dir: Path, target: str, env: dict, vs_dir: Path, builder: dict) -> Path:
    lock = tomllib.loads((WORKSPACE / 'Cargo.lock').read_text(encoding='utf-8'))
    pkg = next(item for item in lock['package'] if item['name'] == 'openssl-src')
    identity = {
        'target': target,
        'source': pkg['checksum'],
        'builder': builder,
        'assembly': False,
        'debug': 'embedded',
    }
    key = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()[:16]
    base_dir = work_dir.resolve() / 'openssl' / key
    install_dir = base_dir / 'install'
    receipt = install_dir / 'complete.json'
    if receipt.is_file() and read_json(receipt).get('identity') == identity:
        if (install_dir / 'lib/libcrypto.lib').is_file() and (install_dir / 'lib/libssl.lib').is_file():
            print(f'Reusing cached static OpenSSL for {target}: {install_dir}', flush=True)
            return install_dir
    crate_name = f"openssl-src-{pkg['version']}.crate"
    crate_path = tools_dir.resolve() / 'downloads' / crate_name
    url = 'https://static.crates.io/crates/openssl-src/' + urllib.parse.quote(crate_name, safe='')
    download_verified(url, crate_path, pkg['checksum'])

    arch = 'arm64' if target.startswith('aarch64') else 'amd64'
    native_env = load_vs_dev_env(vs_dir, env, arch, full=True)
    native_env.pop('MAKEFLAGS', None)
    native_env['_CL_'] = (native_env.get('_CL_', '') + ' /Z7').strip()

    src_dir = base_dir / 'src'
    shutil.rmtree(src_dir, ignore_errors=True)
    src_dir.mkdir(parents=True, exist_ok=True)
    prefix = f"openssl-src-{pkg['version']}/openssl/"
    with tarfile.open(crate_path) as tf:
        for member in tf.getmembers():
            if member.name.startswith(prefix) and member.name != prefix:
                member.name = member.name[len(prefix):]
                tf.extract(member, src_dir, filter='data')

    started = time.monotonic()
    run(
        [
            'perl', 'Configure',
            'VC-WIN64-ARM' if arch == 'arm64' else 'VC-WIN64A',
            'no-shared', 'no-module', 'no-tests', 'no-comp', 'no-zlib', 'no-asm', 'no-capieng',
            f'--prefix={install_dir}', '--libdir=lib',
        ],
        src_dir,
        native_env,
    )
    run([ensure_jom(tools_dir), '-j', str(os.cpu_count() or 1), 'build_libs'], src_dir, native_env)

    shutil.copytree(src_dir / 'include/openssl', install_dir / 'include/openssl', dirs_exist_ok=True)
    (install_dir / 'lib').mkdir(parents=True, exist_ok=True)
    for lib_name in ('libcrypto.lib', 'libssl.lib'):
        shutil.copyfile(src_dir / lib_name, install_dir / 'lib' / lib_name)
    save_json(
        receipt,
        {
            'identity': identity,
            'seconds': round(time.monotonic() - started, 1),
            'libraries': {p.name: sha256_file(p) for p in (install_dir / 'lib').glob('*.lib')},
        },
    )
    print(f'Static OpenSSL built for {target} in {time.monotonic() - started:.1f}s', flush=True)
    return install_dir


def archive_standalone(archive: Path, binary: Path, payload_name: str) -> None:
    partial = archive.with_suffix(archive.suffix + '.partial')
    try:
        with partial.open('wb') as raw, \
                gzip.GzipFile(fileobj=raw, mode='wb', filename='', mtime=0) as compressed, \
                tarfile.open(fileobj=compressed, mode='w', format=tarfile.USTAR_FORMAT) as bundle:
            info = tarfile.TarInfo(payload_name)
            info.size = binary.stat().st_size
            info.mode = 0o755
            info.mtime = 0
            with binary.open('rb') as stream:
                bundle.addfile(info, stream)
        partial.replace(archive)
    finally:
        partial.unlink(missing_ok=True)


def read_product_version(product: str) -> str:
    prefix = PRODUCTS[product][0]
    manifest = WORKSPACE / 'apps' / f'{prefix}-client' / 'Cargo.toml'
    return tomllib.loads(manifest.read_text(encoding='utf-8'))['package']['version']


def build_package(args) -> None:
    if args.target not in TARGETS:
        raise ValueError(f'Unsupported target: {args.target}')
    target_os, arch = TARGETS[args.target]
    allowed_formats = ('tar.gz',) if args.distribution == 'STANDALONE' else DESKTOP_FORMATS[target_os]
    if args.format not in allowed_formats:
        raise ValueError(f'Unsupported format {args.format} for {target_os}/{args.distribution}')
    if target_os == 'windows' and os.name != 'nt':
        raise ValueError('Windows packages must be built on a Windows host')
    if target_os == 'linux' and platform.system() != 'Linux':
        raise ValueError('Linux packages must be built on a Linux host')

    commit, tree = git_identity()
    work_dir = args.work_dir.resolve()
    tools_dir = args.tools_dir.resolve()
    output_dir = args.output.resolve()
    work_dir.mkdir(parents=True, exist_ok=True)
    tools_dir.mkdir(parents=True, exist_ok=True)
    output_dir.mkdir(parents=True, exist_ok=True)

    env = clean_env(os.environ, args.distribution)
    cargo_target_dir = work_dir / 'cargo-target'
    env['CARGO_TARGET_DIR'] = str(cargo_target_dir)

    rustc_vv = subprocess.check_output(['rustc', '-vV'], env=env, text=True).strip()
    if os.name == 'nt':
        env, vs_dir = windows_host_environment(env)
        vc_tools = env.get('VCToolsInstallDir') or env.get('VCTOOLSINSTALLDIR')
        cl_exe = Path(vc_tools) / 'bin/Hostx64/x64/cl.exe'
        clang_exe = Path(shutil.which('clang', path=env.get('PATH')) or r'C:\Program Files\LLVM\bin\clang.exe')
        builder_info = {
            'rust': rustc_vv,
            'sdk': env.get('WindowsSDKVersion') or env.get('WINDOWSSDKVERSION'),
            'msvc': sha256_file(cl_exe),
            'llvm': sha256_file(clang_exe),
        }
        openssl_dir = prepare_windows_openssl(work_dir, tools_dir, args.target, env, vs_dir, builder_info)
        env.update(OPENSSL_DIR=str(openssl_dir), OPENSSL_STATIC='1', OPENSSL_NO_VENDOR='1')
        builder_str = json.dumps(builder_info, sort_keys=True)
    else:
        builder_str = json.dumps({'rust': rustc_vv, 'os': 'linux-native', 'tauri': TAURI_VERSION}, sort_keys=True)

    prefix, app_name, cli_name = PRODUCTS[args.product]
    version = read_product_version(args.product)
    binary_name = prefix + ('-desktop' if args.distribution == 'DESKTOP' else '-client')
    if target_os == 'windows':
        binary_name += '.exe'

    compile_group_dir = work_dir / 'compiled' / f'{args.product.lower()}-{args.target}-{args.distribution.lower()}'
    compile_receipt_path = compile_group_dir / 'client-compile.json'
    compiled_binary = compile_group_dir / binary_name
    identity = {
        'sourceCommit': commit,
        'sourceTree': tree,
        'product': args.product,
        'target': args.target,
        'distribution': args.distribution,
        'builder': builder_str,
    }

    if compile_receipt_path.is_file() and compiled_binary.is_file():
        existing = read_json(compile_receipt_path)
        if existing.get('identity') == identity and sha256_file(compiled_binary) == existing.get('sha256'):
            print(f'Reusing compiled binary: {compiled_binary}', flush=True)
            compile_record = existing
        else:
            compile_record = None
    else:
        compile_record = None

    if compile_record is None:
        if not args.skip_frontend:
            run(['node', WORKSPACE / 'scripts/client-release/prepare-frontend.mjs', args.product], WORKSPACE, env)
        if args.distribution == 'DESKTOP':
            host = 'x86_64-pc-windows-msvc' if os.name == 'nt' else args.target
            tauri_bin_dir = ensure_tauri_cli(tools_dir, host)
            compile_env = dict(env)
            compile_env['PATH'] = str(tauri_bin_dir) + os.pathsep + compile_env.get('PATH', '')
            run(
                [
                    'cargo', 'tauri', 'build', '--ci', '--no-bundle', '--target', args.target,
                    '--config', '{"build":{"beforeBuildCommand":""}}',
                    '--', '--locked', '--profile', 'client-release',
                ],
                WORKSPACE / 'apps' / f'{prefix}-desktop',
                compile_env,
            )
        else:
            run(
                [
                    'cargo', 'build', '--locked', '--profile', 'client-release',
                    '--target', args.target, '--package', f'{prefix}-client',
                ],
                WORKSPACE,
                env,
            )
        built_binary = cargo_target_dir / args.target / 'client-release' / binary_name
        compile_group_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(built_binary, compiled_binary)
        compile_record = {
            'identity': identity,
            'binary': binary_name,
            'sha256': sha256_file(compiled_binary),
            'sizeBytes': compiled_binary.stat().st_size,
            'version': version,
        }
        save_json(compile_receipt_path, compile_record)

    base = app_name.replace(' ', '-') + ('-CLI' if args.distribution == 'STANDALONE' else '')
    base += f"-{version}-{target_os}-{'x64' if arch == 'amd64' else arch}"

    if args.distribution == 'STANDALONE':
        payload_name = f'{app_name} CLI.exe' if target_os == 'windows' else f'{cli_name}-cli'
        archive = output_dir / f'{base}.tar.gz'
        archive_standalone(archive, compiled_binary, payload_name)
    else:
        bundle_root = work_dir / 'bundles' / f'{args.product.lower()}-{args.target}-{args.format}'
        shutil.rmtree(bundle_root, ignore_errors=True)
        tauri_target = bundle_root / 'tauri-target'
        stage_release = tauri_target / args.target / 'release'
        stage_release.mkdir(parents=True, exist_ok=True)
        shutil.copy2(compiled_binary, stage_release / binary_name)
        bundler_cache = bundle_root / 'bundler-cache'
        bundler_cache.mkdir(parents=True, exist_ok=True)

        bundle_env = clean_env(env, args.distribution)
        bundle_env['CARGO_TARGET_DIR'] = str(tauri_target)
        bundle_env['LOCALAPPDATA' if os.name == 'nt' else 'XDG_CACHE_HOME'] = str(bundler_cache)
        host = 'x86_64-pc-windows-msvc' if os.name == 'nt' else args.target
        tauri_bin_dir = ensure_tauri_cli(tools_dir, host)
        bundle_env['PATH'] = str(tauri_bin_dir) + os.pathsep + bundle_env.get('PATH', '')
        if target_os == 'windows':
            install_windows_bundle_tools(tools_dir, tauri_target / '.tauri')

        run(
            [
                'cargo', 'tauri', 'bundle', '--ci', '--target', args.target, '--bundles', args.format,
                '--config', '{"build":{"beforeBuildCommand":"","beforeBundleCommand":""},"bundle":{"useLocalToolsDir":true}}',
            ],
            WORKSPACE / 'apps' / f'{prefix}-desktop',
            bundle_env,
        )
        candidates = list((stage_release / 'bundle' / args.format).glob('*' + EXTENSIONS[args.format]))
        if len(candidates) != 1:
            raise ValueError(f'Expected exactly one {args.format} bundle, found: {candidates}')
        archive = output_dir / (base + EXTENSIONS[args.format])
        shutil.copyfile(candidates[0], archive)

    artifact = {
        'schemaVersion': 'primerouter-artifact-manifest-v1',
        'product': args.product,
        'version': version,
        'distributionKind': args.distribution,
        'targetOs': target_os,
        'targetArch': arch,
        'packageFormat': args.format,
        'fileName': archive.name,
        'contentType': CONTENT_TYPES[args.format],
        'sizeBytes': archive.stat().st_size,
        'sha256': sha256_file(archive),
    }
    ready_name = archive.name + '.ready.json'
    save_json(output_dir / ready_name, {'sourceCommit': commit, 'sourceTree': tree, 'artifact': artifact})
    save_json(output_dir / 'client-compile.json', compile_record)
    save_json(
        output_dir / 'client-package.json',
        {
            'archive': archive.name,
            'ready': ready_name,
            'artifact': artifact,
            'sourceCommit': commit,
            'sourceTree': tree,
            'binarySha256': compile_record['sha256'],
        },
    )
    print(f'Built unsigned package: {archive} (sha256={artifact["sha256"]})', flush=True)


def build_docker_binary(args) -> None:
    if args.target not in ('x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu'):
        raise ValueError(f'Docker client binary requires a Linux target: {args.target}')
    if platform.system() != 'Linux':
        raise ValueError('Linux Docker client binary must be built on a Linux host')

    commit, tree = git_identity()
    _, arch = TARGETS[args.target]
    prefix = PRODUCTS[args.product][0]
    binary_name = f'{prefix}-client'
    version = read_product_version(args.product)

    work_dir = args.work_dir.resolve()
    output_dir = args.output.resolve()
    work_dir.mkdir(parents=True, exist_ok=True)
    bin_dir = output_dir / 'binaries' / arch
    bin_dir.mkdir(parents=True, exist_ok=True)

    env = clean_env(os.environ, 'DOCKER_COMPOSE')
    cargo_target_dir = work_dir / 'cargo-target'
    env['CARGO_TARGET_DIR'] = str(cargo_target_dir)

    if not args.skip_frontend:
        run(['node', WORKSPACE / 'scripts/client-release/prepare-frontend.mjs', args.product], WORKSPACE, env)
    run(
        [
            'cargo', 'build', '--locked', '--profile', 'client-release',
            '--target', args.target, '--package', binary_name,
        ],
        WORKSPACE,
        env,
    )
    built = cargo_target_dir / args.target / 'client-release' / binary_name
    dst = bin_dir / binary_name
    shutil.copy2(built, dst)
    dst.chmod(0o755)

    meta = {
        'product': args.product,
        'arch': arch,
        'binaryName': binary_name,
        'relativePath': f'binaries/{arch}/{binary_name}',
        'version': version,
        'sourceCommit': commit,
        'sourceTree': tree,
        'sha256': sha256_file(dst),
        'sizeBytes': dst.stat().st_size,
    }
    save_json(output_dir / 'gha-compile.json', meta)
    print('Built Docker client binary:', json.dumps(meta), flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)

    prep = sub.add_parser('prepare-windows-tools')
    prep.add_argument('--dir', type=Path, required=True)

    pkg = sub.add_parser('package')
    pkg.add_argument('--product', choices=sorted(PRODUCTS), required=True)
    pkg.add_argument('--target', choices=sorted(TARGETS), required=True)
    pkg.add_argument('--distribution', choices=['STANDALONE', 'DESKTOP'], required=True)
    pkg.add_argument('--format', required=True)
    pkg.add_argument('--output', type=Path, required=True)
    pkg.add_argument('--work-dir', type=Path, default=WORKSPACE / 'target/ci-work')
    pkg.add_argument('--tools-dir', type=Path, default=WORKSPACE / 'target/ci-tools')
    pkg.add_argument('--skip-frontend', action='store_true')

    docker_bin = sub.add_parser('docker-binary')
    docker_bin.add_argument('--product', choices=sorted(PRODUCTS), required=True)
    docker_bin.add_argument('--target', choices=['x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu'], required=True)
    docker_bin.add_argument('--output', type=Path, required=True)
    docker_bin.add_argument('--work-dir', type=Path, default=WORKSPACE / 'target/ci-work')
    docker_bin.add_argument('--skip-frontend', action='store_true')

    args = parser.parse_args()
    if args.action == 'prepare-windows-tools':
        prepare_windows_bundle_tools(args.dir.resolve())
    elif args.action == 'package':
        build_package(args)
    else:
        build_docker_binary(args)


if __name__ == '__main__':
    main()
