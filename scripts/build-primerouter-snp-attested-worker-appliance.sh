#!/usr/bin/env bash
set -euo pipefail
umask 022

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
WORKSPACE_DIR="${REPO_ROOT}"
APPLIANCE_DIR="${WORKSPACE_DIR}/apps/primerouter-attested-worker/snp-appliance"

ATTESTED_WORKER_VERSION="$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "${APPLIANCE_DIR}/../Cargo.toml")"
if [[ -z "${ATTESTED_WORKER_VERSION}" ]]; then
  ATTESTED_WORKER_VERSION="$(awk -F '"' '/^\[workspace.package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "${WORKSPACE_DIR}/Cargo.toml")"
fi
OUTPUT_DIR="${OUTPUT_DIR:-${REPO_ROOT}/build/snp-attested-worker/${ATTESTED_WORKER_VERSION}}"
RUST_TARGET="${RUST_TARGET:-x86_64-unknown-linux-gnu}"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${WORKSPACE_DIR}/target}"
KERNEL_IMAGE="${KERNEL_IMAGE:-}"
KERNEL_CMDLINE="${KERNEL_CMDLINE:-console=ttyS0 panic=1 reboot=t rdinit=/init primerouter.appliance=attested-worker-snp}"
SEV_SNP_VMPL="${SEV_SNP_VMPL:-0}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"
ATTESTED_WORKER_BINARY="${ATTESTED_WORKER_BINARY:-}"
BUSYBOX="${BUSYBOX:-}"

ROOT_DIR="${OUTPUT_DIR}/root"
INITRAMFS_IMAGE="${OUTPUT_DIR}/primerouter-snp-attested-worker.initramfs.cpio.gz"
MANIFEST_FILE="${OUTPUT_DIR}/primerouter-snp-attested-worker.manifest.json"
HOST_DATA_FILE="${OUTPUT_DIR}/primerouter-snp-attested-worker.host-data.hex"
LAUNCH_FILE="${OUTPUT_DIR}/primerouter-snp-attested-worker.launch.json"
KERNEL_IMAGE_MANIFEST_PATH="${KERNEL_IMAGE_MANIFEST_PATH:-$(basename "${KERNEL_IMAGE:-kernel}")}"
INITRAMFS_MANIFEST_PATH="${INITRAMFS_MANIFEST_PATH:-$(basename "${INITRAMFS_IMAGE}")}"
MANIFEST_FILE_MANIFEST_PATH="${MANIFEST_FILE_MANIFEST_PATH:-$(basename "${MANIFEST_FILE}")}"
KERNEL_IMAGE_LAUNCH_PATH="${KERNEL_IMAGE_LAUNCH_PATH:-${KERNEL_IMAGE}}"
INITRAMFS_IMAGE_LAUNCH_PATH="${INITRAMFS_IMAGE_LAUNCH_PATH:-${INITRAMFS_IMAGE}}"
MANIFEST_FILE_LAUNCH_PATH="${MANIFEST_FILE_LAUNCH_PATH:-${MANIFEST_FILE}}"

log() {
  printf '[build-primerouter-snp-attested-worker-appliance] %s\n' "$*"
}

fail() {
  printf '[build-primerouter-snp-attested-worker-appliance] ERROR: %s\n' "$*" >&2
  exit 1
}

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || fail "$1 is required."
}

sha256_file() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  else
    shasum -a 256 "$file" | awk '{print $1}'
  fi
}

copy_file_preserving_path() {
  local source="$1"
  local destination="${ROOT_DIR}${source}"
  mkdir -p "$(dirname "$destination")"
  cp -L "$source" "$destination"
}

copy_elf_deps() {
  local elf="$1"
  if ! command -v ldd >/dev/null 2>&1; then
    log "ldd is unavailable; assuming ${elf} is static or dependencies are supplied externally."
    return 0
  fi
  while IFS= read -r dep; do
    [[ -n "$dep" && -f "$dep" ]] || continue
    copy_file_preserving_path "$dep"
  done < <(ldd "$elf" 2>/dev/null | awk '/=> \// { print $3 } /^\// { print $1 }')
}

write_runtime_env() {
  mkdir -p "${ROOT_DIR}/etc/primerouter"
  {
    printf 'PRIMEROUTER_SEV_SNP_VMPL=%s\n' "${SEV_SNP_VMPL}"
  } > "${ROOT_DIR}/etc/primerouter/runtime.env"
}

usage() {
  cat <<'USAGE'
usage:
  KERNEL_IMAGE=/path/to/bzImage scripts/build-primerouter-snp-attested-worker-appliance.sh

env:
  KERNEL_IMAGE       Required SNP guest kernel image. Its hash is recorded in the release manifest.
  Worker version is read from Cargo.toml; it is not an environment override.
  OUTPUT_DIR         Output directory, default build/snp-attested-worker/$ATTESTED_WORKER_VERSION.
  ATTESTED_WORKER_BINARY      Optional prebuilt primerouter-attested-worker binary.
  RUST_TARGET        Cargo target when ATTESTED_WORKER_BINARY is not set, default x86_64-unknown-linux-gnu.
  CARGO_TARGET_DIR   Cargo target directory, default target.
  BUSYBOX            Optional BusyBox binary path, default command -v busybox.
  KERNEL_CMDLINE     Measured kernel cmdline, default immutable initramfs boot line.
  SEV_SNP_VMPL       Expected VMPL for report requests, default 0.
  SOURCE_DATE_EPOCH  Reproducible initramfs mtime epoch, default 0.
USAGE
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi

[[ -n "${KERNEL_IMAGE}" ]] || fail "KERNEL_IMAGE is required."
[[ -f "${KERNEL_IMAGE}" ]] || fail "KERNEL_IMAGE does not exist: ${KERNEL_IMAGE}"

require_cmd cargo
require_cmd cpio
require_cmd gzip
require_cmd python3
require_cmd awk
command -v sha256sum >/dev/null 2>&1 || require_cmd shasum
CPIO_HELP="$(cpio --help 2>/dev/null || true)"
[[ "${CPIO_HELP}" == *"--owner"* ]] || fail "GNU cpio with --owner is required for reproducible initramfs metadata; use the Docker builder."
CPIO_REPRODUCIBLE_ARGS=(--owner=0:0)
if [[ "${CPIO_HELP}" == *"--reproducible"* ]]; then
  CPIO_REPRODUCIBLE_ARGS+=(--reproducible)
fi

if [[ -z "${BUSYBOX}" ]]; then
  BUSYBOX="$(command -v busybox || true)"
fi
[[ -n "${BUSYBOX}" && -f "${BUSYBOX}" ]] || fail "BusyBox is required; set BUSYBOX=/path/to/busybox."

if [[ -z "${ATTESTED_WORKER_BINARY}" ]]; then
  log "Building primerouter-attested-worker for ${RUST_TARGET}."
  export CARGO_TARGET_DIR
  (
    cd "${WORKSPACE_DIR}"
    cargo build --locked --release -p primerouter-attested-worker --features transport-fingerprint --target "${RUST_TARGET}"
  )
  ATTESTED_WORKER_BINARY="${CARGO_TARGET_DIR}/${RUST_TARGET}/release/primerouter-attested-worker"
fi
[[ -f "${ATTESTED_WORKER_BINARY}" ]] || fail "worker binary does not exist: ${ATTESTED_WORKER_BINARY}"

rm -rf "${ROOT_DIR}"
mkdir -p "${ROOT_DIR}"/{bin,sbin,usr/local/bin,etc/ssl/certs,dev,proc,sys,run,tmp,var/lib/primerouter}

log "Assembling initramfs root at ${ROOT_DIR}."
install -m 0755 "${BUSYBOX}" "${ROOT_DIR}/bin/busybox"
for applet in sh mount mountpoint mkdir chmod printf sleep cat awk; do
  ln -s busybox "${ROOT_DIR}/bin/${applet}"
done
install -m 0755 "${ATTESTED_WORKER_BINARY}" "${ROOT_DIR}/usr/local/bin/primerouter-attested-worker"
install -m 0755 "${APPLIANCE_DIR}/init" "${ROOT_DIR}/init"
write_runtime_env

if [[ -f /etc/ssl/certs/ca-certificates.crt ]]; then
  cp /etc/ssl/certs/ca-certificates.crt "${ROOT_DIR}/etc/ssl/certs/ca-certificates.crt"
fi

copy_elf_deps "${ATTESTED_WORKER_BINARY}"
copy_elf_deps "${BUSYBOX}"

python3 - "${ROOT_DIR}" "${SOURCE_DATE_EPOCH}" <<'PY'
import os
import sys

root, epoch = sys.argv[1], int(sys.argv[2])
for current_root, dirs, files in os.walk(root):
    dirs.sort()
    files.sort()
    for name in [*dirs, *files]:
        path = os.path.join(current_root, name)
        try:
            os.utime(path, (epoch, epoch), follow_symlinks=False)
        except (NotImplementedError, OSError):
            os.utime(path, (epoch, epoch))
os.utime(root, (epoch, epoch))
PY

log "Writing initramfs ${INITRAMFS_IMAGE}."
mkdir -p "${OUTPUT_DIR}"
(
  cd "${ROOT_DIR}"
  find . -print0 | LC_ALL=C sort -z | cpio --null -o --format=newc "${CPIO_REPRODUCIBLE_ARGS[@]}" 2>/dev/null | gzip -n > "${INITRAMFS_IMAGE}"
)

KERNEL_SHA256="$(sha256_file "${KERNEL_IMAGE}")"
INITRAMFS_SHA256="$(sha256_file "${INITRAMFS_IMAGE}")"
ATTESTED_WORKER_SHA256="$(sha256_file "${ATTESTED_WORKER_BINARY}")"
BUSYBOX_SHA256="$(sha256_file "${BUSYBOX}")"

python3 - "${MANIFEST_FILE}" <<'PY' \
  "${ATTESTED_WORKER_VERSION}" \
  "${KERNEL_IMAGE_MANIFEST_PATH}" \
  "${KERNEL_SHA256}" \
  "${INITRAMFS_MANIFEST_PATH}" \
  "${INITRAMFS_SHA256}" \
  "${ATTESTED_WORKER_SHA256}" \
  "${BUSYBOX_SHA256}" \
  "${KERNEL_CMDLINE}" \
  "${SEV_SNP_VMPL}" \
  "${SOURCE_DATE_EPOCH}"
import hashlib
import json
import sys

(
    manifest_path,
    attested_worker_version,
    kernel_image,
    kernel_sha256,
    initramfs_image,
    initramfs_sha256,
    attested_worker_sha256,
    busybox_sha256,
    kernel_cmdline,
    vmpl,
    source_date_epoch,
) = sys.argv[1:12]

manifest = {
    "schema": "primerouter.snp_attested_worker_release.v1",
    "attestedWorkerVersion": attested_worker_version,
    "teeProfile": "sev_snp",
    "evidenceFormat": "amd_sev_snp_report",
    "guestShape": "initramfs-only",
    "kernel": {"path": kernel_image, "sha256": kernel_sha256},
    "initramfs": {"path": initramfs_image, "sha256": initramfs_sha256},
    "attestedWorkerBinary": {"name": "primerouter-attested-worker", "sha256": attested_worker_sha256},
    "busybox": {"sha256": busybox_sha256},
    "kernelCmdline": kernel_cmdline,
    "kernelCmdlineSha256": hashlib.sha256(kernel_cmdline.encode()).hexdigest(),
    "expectedVmpl": int(vmpl),
    "sourceDateEpoch": int(source_date_epoch),
    "immutability": {
        "rootfs": "initramfs",
        "ssh": "absent",
        "cloudInit": "absent",
        "packageManager": "absent",
        "attestedWorkerLauncher": "/init execs /usr/local/bin/primerouter-attested-worker",
    },
    "runtimeConfigAllowlist": [
        "PRIMEROUTER_ATTESTED_WORKER_API_KEY",
        "PRIMEROUTER_WORKER_BOOTSTRAP_TIMEOUT_MS",
    ],
    "hostData": "sha256(manifest.json canonical bytes)",
}
encoded = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode()
with open(manifest_path, "wb") as handle:
    handle.write(encoded)
    handle.write(b"\n")
PY

HOST_DATA_SHA256="$(sha256_file "${MANIFEST_FILE}")"
printf '%s\n' "${HOST_DATA_SHA256}" > "${HOST_DATA_FILE}"

python3 - "${LAUNCH_FILE}" <<'PY' \
  "${ATTESTED_WORKER_VERSION}" \
  "${KERNEL_IMAGE_LAUNCH_PATH}" \
  "${INITRAMFS_IMAGE_LAUNCH_PATH}" \
  "${KERNEL_CMDLINE}" \
  "${MANIFEST_FILE_LAUNCH_PATH}" \
  "${HOST_DATA_SHA256}"
import json
import sys

launch_path, attested_worker_version, kernel_image, initramfs_image, kernel_cmdline, manifest_file, host_data = sys.argv[1:8]
launch = {
    "schema": "primerouter.snp_attested_worker_launch.v1",
    "attestedWorkerVersion": attested_worker_version,
    "kernelImage": kernel_image,
    "initramfsImage": initramfs_image,
    "kernelCmdline": kernel_cmdline,
    "manifestFile": manifest_file,
    "hostDataHex": host_data,
}
with open(launch_path, "w", encoding="utf-8") as handle:
    json.dump(launch, handle, indent=2)
    handle.write("\n")
PY

log "Wrote initramfs: ${INITRAMFS_IMAGE}"
log "Wrote release manifest: ${MANIFEST_FILE}"
log "Wrote SNP HOST_DATA hex: ${HOST_DATA_FILE}"
log "Wrote launch descriptor: ${LAUNCH_FILE}"
log "Launch the SNP CVM with host_data=$(cat "${HOST_DATA_FILE}") and publish registry from its attestation evidence."
