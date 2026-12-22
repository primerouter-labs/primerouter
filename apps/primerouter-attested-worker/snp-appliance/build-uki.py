#!/usr/bin/env python3
"""Assemble an initramfs-only UKI from explicit Linux build inputs."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tomllib


def main():
    os.umask(0o022)
    parser = argparse.ArgumentParser()
    parser.add_argument('--worker-binary', type=Path, required=True)
    parser.add_argument('--kernel', type=Path, required=True)
    parser.add_argument('--kernel-version', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--os-root', type=Path, help='Explicit immutable OS source carried by the selected builder')
    args = parser.parse_args()
    if platform.system() != 'Linux' or platform.machine() != 'x86_64':
        parser.error('Build in a Linux/amd64 environment')
    args.output.mkdir(parents=True, exist_ok=True)
    root = args.output / 'root'
    if root.exists():
        parser.error('Use a fresh output directory')
    source = Path(__file__).resolve().parent
    package = tomllib.loads((source.parent / 'Cargo.toml').read_text())['package']
    version = package.get('version')
    if isinstance(version, dict) and version.get('workspace') is True:
        version = tomllib.loads((source.parents[2] / 'Cargo.toml').read_text())['workspace']['package']['version']
    if not isinstance(version, str) or not version.strip():
        parser.error('Worker package version is missing')
    for name in ('bin', 'sbin', 'usr/bin', 'usr/sbin', 'usr/local/bin', 'usr/local/lib/primerouter',
                 'etc/ssl/certs', 'etc/primerouter', 'dev', 'proc', 'sys', 'run', 'tmp', 'var/lib', 'var/log'):
        (root / name).mkdir(parents=True, exist_ok=True)

    if args.os_root:
        shutil.copytree(args.os_root, root, dirs_exist_ok=True, symlinks=True)

    copied = set()

    def copy_elf(file, destination=None):
        file = Path(file)
        destination = destination or file
        target = root / str(destination).lstrip('/')
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(file, target, follow_symlinks=True)
        if file in copied:
            return
        copied.add(file)
        dependencies = subprocess.run(['ldd', str(file)], capture_output=True, text=True).stdout
        for name in re.findall(r'(?:=>\s+|^\s*)(/\S+)', dependencies, re.MULTILINE):
            path = Path(name)
            if path.is_file():
                copy_elf(path)

    if args.os_root:
        shutil.copy2(args.worker_binary, root / 'usr/local/bin/primerouter-attested-worker')
        (root / 'usr/local/bin/primerouter-attested-worker').chmod(0o755)
        for name in ('awk', 'mkswap', 'swapon'):
            link = root / 'bin' / name
            link.unlink(missing_ok=True)
            link.symlink_to('busybox')
    else:
        binaries = {
            '/bin/busybox': '/usr/bin/busybox',
            '/sbin/ip': '/usr/sbin/ip',
            '/sbin/modprobe': '/usr/bin/kmod',
            '/usr/sbin/xtables-nft-multi': '/usr/sbin/xtables-nft-multi',
            '/usr/bin/netbird': '/usr/bin/netbird',
            '/usr/bin/openssl': '/usr/bin/openssl',
            '/usr/bin/python3': sys.executable,
            '/usr/local/bin/primerouter-attested-worker': str(args.worker_binary),
        }
        for destination, file in binaries.items():
            copy_elf(file, Path(destination))
        for applet in ('sh', 'mount', 'umount', 'mkdir', 'chmod', 'sleep', 'cat', 'reboot',
                       'awk', 'mkswap', 'swapon'):
            (root / 'bin' / applet).symlink_to('busybox')
        for name in ('iptables', 'iptables-save', 'iptables-restore', 'ip6tables', 'ip6tables-save', 'ip6tables-restore'):
            (root / 'usr/sbin' / name).symlink_to('xtables-nft-multi')
        python_lib = Path('/usr/lib') / ('python' + platform.python_version_tuple()[0] + '.' + platform.python_version_tuple()[1])
        shutil.copytree(python_lib, root / python_lib.relative_to('/'),
                        ignore=shutil.ignore_patterns('__pycache__', '*.pyc', 'test', 'tests', 'ensurepip', 'idlelib', 'tkinter'))
        yaml_lib = Path('/usr/lib/python3/dist-packages/yaml')
        shutil.copytree(yaml_lib, root / yaml_lib.relative_to('/'), ignore=shutil.ignore_patterns('__pycache__', '*.pyc'))
        xtables = Path('/usr/lib/x86_64-linux-gnu/xtables')
        shutil.copytree(xtables, root / xtables.relative_to('/'))
        for file in (root / 'usr/lib').rglob('*.so'):
            copy_elf(Path('/') / file.relative_to(root))
    modules = Path('/usr/lib/modules') / args.kernel_version
    module_root = root / 'lib/modules' / args.kernel_version
    module_root.mkdir(parents=True, exist_ok=True)
    drivers = ('zram lz4 virtio_pci virtio_net virtio_blk virtio_scsi ata_piix ahci sd_mod sr_mod isofs '
               'sev_guest tun wireguard nf_tables nf_conntrack nf_conntrack_netlink nfnetlink '
               'nft_chain_nat nft_compat nft_counter nft_reject nft_reject_ipv4 nft_reject_ipv6 '
               'nft_log nft_tproxy nft_ct nft_socket nft_masq nft_redir nft_fib nft_fib_inet '
               'nft_fib_ipv4 nft_fib_ipv6 nft_set_pipapo nft_set_rbtree nft_set_bitmap nft_set_hash '
               'ip_tables ip6_tables iptable_filter ip6table_filter iptable_nat ip6table_nat '
               'iptable_mangle ip6table_mangle ip_set ip_set_hash_net ip_set_hash_ip ip_set_hash_netnet '
               'xt_set xt_MASQUERADE xt_conntrack xt_tcpudp xt_comment xt_mark xt_CT xt_LOG '
               'xt_limit xt_multiport xt_addrtype xt_connmark xt_owner xt_state xt_REJECT ip6t_REJECT').split()
    for driver in drivers:
        result = subprocess.run(['modprobe', '--show-depends', '--set-version', args.kernel_version, driver],
                                capture_output=True, text=True)
        if result.returncode:
            if driver in ('zram', 'lz4', 'virtio_net', 'sr_mod', 'isofs', 'sev_guest', 'tun', 'wireguard', 'nf_tables'):
                raise RuntimeError('Required kernel driver unavailable: ' + driver)
            continue
        for line in result.stdout.splitlines():
            if not line.startswith('insmod '):
                continue
            file = Path(line.split()[1]).resolve()
            target = module_root / file.relative_to(modules.resolve())
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(file, target)
    for name in ('modules.builtin', 'modules.builtin.modinfo', 'modules.order'):
        shutil.copy2(modules / name, module_root / name)
    subprocess.run(['depmod', '-b', str(root), args.kernel_version], check=True)
    if not args.os_root:
        shutil.copy2('/etc/ssl/certs/ca-certificates.crt', root / 'etc/ssl/certs/ca-certificates.crt')
    (root / 'etc/nsswitch.conf').write_text('hosts: files dns\n')
    (root / 'etc/hosts').write_text('127.0.0.1 localhost\n')
    (root / 'etc/resolv.conf').write_text('')
    (root / 'etc/passwd').write_text('root:x:0:0:root:/root:/bin/false\n')
    (root / 'etc/group').write_text('root:x:0:\n')
    (root / 'etc/os-release').write_text('ID=primerouter\nNAME="PrimeRouter Worker"\nVERSION_ID=' + version + '\n')
    (root / 'etc/primerouter/openssl-bootstrap.cnf').write_text('[req]\ndistinguished_name=dn\n[dn]\n')
    (root / 'etc/primerouter/worker-version').write_text(version + '\n')
    shutil.copy2(source / 'bootstrap.py', root / 'usr/local/lib/primerouter/bootstrap.py')
    shutil.copy2(source / 'setup-zram', root / 'usr/local/lib/primerouter/setup-zram')
    # bootstrap loads this measured sibling by absolute filename under python -I;
    # no current-directory/PYTHONPATH import or new site package is needed.
    shutil.copy2(source / 'lifecycle_telemetry.py', root / 'usr/local/lib/primerouter/lifecycle_telemetry.py')
    shutil.copy2(source / 'dhcp.py', root / 'usr/local/lib/primerouter/dhcp.py')
    shutil.copy2(source / 'dhcp-hook', root / 'usr/local/lib/primerouter/dhcp-hook')
    (root / 'usr/local/lib/primerouter/dhcp-hook').chmod(0o755)
    shutil.copy2(source / 'init-uki', root / 'init')
    (root / 'init').chmod(0o755)
    files = sorted(root.rglob('*'))
    hashes = {str(file.relative_to(root)): hashlib.sha256(file.read_bytes()).hexdigest()
              for file in files if file.is_file() and not file.is_symlink()}
    for file in files + [root]:
        os.utime(file, (0, 0), follow_symlinks=False)
    initrd = args.output / 'worker.initrd.cpio.gz'
    paths = [b'.'] + [b'./' + str(file.relative_to(root)).encode() for file in files]
    archive = args.output / 'worker.cpio'
    with archive.open('wb') as output:
        subprocess.run(['cpio', '--null', '-o', '--format=newc', '--owner=0:0', '--reproducible',
                        '--io-size=1048576'],
                       cwd=root, input=b'\0'.join(sorted(paths)) + b'\0', stdout=output,
                       stderr=subprocess.PIPE, check=True)
    with initrd.open('wb') as output:
        subprocess.run(['gzip', '-n', '-6', '-c', str(archive)], stdout=output, check=True)
    archive.unlink()
    image = args.output / 'primerouter-worker.efi'
    cmdline = 'console=tty1 console=ttyS0 panic=5 reboot=t rdinit=/init primerouter.appliance=attested-worker-snp'
    subprocess.run(['/usr/lib/systemd/ukify', 'build', '--linux=' + str(args.kernel),
                    '--initrd=' + str(initrd), '--uname=' + args.kernel_version, '--cmdline=' + cmdline,
                    '--os-release=ID=primerouter\nNAME=PrimeRouter Worker\nVERSION_ID=' + version,
                    '--output=' + str(image)], env=dict(os.environ, SOURCE_DATE_EPOCH='0'), check=True)
    manifest = {'schema': 'primerouter.sev_snp_worker_uki.v1', 'workerVersion': version,
                'kernelVersion': args.kernel_version, 'kernelCmdline': cmdline, 'guestShape': 'initramfs-only',
                'kernelSha256': hashlib.sha256(args.kernel.read_bytes()).hexdigest(),
                'initrdSha256': hashlib.sha256(initrd.read_bytes()).hexdigest(),
                'ukiSha256': hashlib.sha256(image.read_bytes()).hexdigest(), 'files': hashes,
                'runtimeConfig': ['workerApiKey', 'netbirdSetupKey', 'bootstrapTimeoutMillis', 'relayGrpcTarget', 'telemetry'], 'credentialsPersisted': False,
                'ssh': False, 'netbirdRemoteJobs': False}
    if args.os_root:
        source_record = args.os_root.parent / 'os-source-manifest.json'
        os_source = json.loads(source_record.read_text())
        manifest['osSource'] = {'sourceRootSha256': os_source['sourceRootSha256'],
                                'manifestSha256': hashlib.sha256(source_record.read_bytes()).hexdigest(),
                                'source': os_source['source']}
    (args.output / 'manifest.json').write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n')
    print(json.dumps({key: manifest[key] for key in ('workerVersion', 'ukiSha256', 'initrdSha256')}))


if __name__ == '__main__':
    main()
