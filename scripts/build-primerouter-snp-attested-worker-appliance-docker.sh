#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd -P)"
APPLIANCE_DIR="${REPO_ROOT}/apps/primerouter-attested-worker/snp-appliance"
DOCKERFILE="${DOCKERFILE:-${APPLIANCE_DIR}/Dockerfile}"
DOCKER_IMAGE="${DOCKER_IMAGE:-primerouter-snp-attested-worker-appliance-builder:latest}"
DOCKER_RUST_IMAGE="${DOCKER_RUST_IMAGE:-rust:1.95-slim-bookworm}"
DOCKER_PLATFORM="${DOCKER_PLATFORM:-linux/amd64}"
CONTAINER_REPO="${CONTAINER_REPO:-/workspace/primerouter}"
CALLER_PWD="$(pwd -P)"

RUST_TARGET="${RUST_TARGET:-x86_64-unknown-linux-gnu}"
OUTPUT_DIR_INPUT="${OUTPUT_DIR:-}"
CONTAINER_BUSYBOX="${CONTAINER_BUSYBOX:-/bin/busybox}"
CARGO_HOME_CONTAINER="/build-cache/cargo-home"
CARGO_TARGET_CONTAINER="/build-cache/target"

log() {
  printf '[build-primerouter-snp-attested-worker-appliance-docker] %s\n' "$*"
}

fail() {
  printf '[build-primerouter-snp-attested-worker-appliance-docker] ERROR: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'USAGE'
usage:
  KERNEL_IMAGE=/path/to/bzImage scripts/build-primerouter-snp-attested-worker-appliance-docker.sh

env:
  KERNEL_IMAGE       Required SNP guest kernel image on the host.
  Worker version is read from its Cargo package, falling back to the workspace version.
  OUTPUT_DIR         Host output directory, default build/snp-attested-worker/$ATTESTED_WORKER_VERSION.
  ATTESTED_WORKER_BINARY      Optional host path to a prebuilt Linux x86_64 worker binary.
  RUST_TARGET        Cargo target inside the container, default x86_64-unknown-linux-gnu.
  KERNEL_CMDLINE     Measured kernel cmdline forwarded to the appliance build.
  SEV_SNP_VMPL       Expected VMPL forwarded to the appliance build.
  DOCKER_IMAGE       Builder image tag, default primerouter-snp-attested-worker-appliance-builder:latest.
  DOCKER_RUST_IMAGE  Rust base image, default rust:1.95-slim-bookworm.
  DOCKER_PLATFORM    Builder platform, default linux/amd64.
  DOCKERFILE         Builder Dockerfile path, default snp-appliance/Dockerfile.
  DOCKER_EXISTING_BUILDER_ID Optional exact local sha256 image ID; inspect and reuse without a registry lookup.
  CONTAINER_BUSYBOX  BusyBox path inside the builder image, default /bin/busybox.
  DOCKER_RUN_AS_ROOT Set true to run the container as root instead of the host UID/GID.
USAGE
}

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || fail "$1 is required."
}

is_true() {
  case "$1" in
    true | TRUE | 1 | yes | YES) return 0 ;;
    *) return 1 ;;
  esac
}

absolute_existing_file() {
  local input="$1"
  local path="$input"
  if [[ "${path}" != /* ]]; then
    path="${CALLER_PWD}/${path}"
  fi
  [[ -f "${path}" ]] || fail "file does not exist: ${input}"
  local dir
  dir="$(cd "$(dirname "${path}")" && pwd -P)"
  printf '%s/%s\n' "${dir}" "$(basename "${path}")"
}

absolute_directory() {
  local input="$1"
  local path="$input"
  if [[ "${path}" != /* ]]; then
    path="${REPO_ROOT}/${path}"
  fi
  mkdir -p "${path}"
  local dir
  dir="$(cd "${path}" && pwd -P)"
  printf '%s\n' "${dir}"
}

path_within() {
  local path="$1"
  local root="$2"
  [[ "${path}" == "${root}" || "${path}" == "${root}/"* ]]
}

repo_container_path() {
  local host_path="$1"
  if [[ "${host_path}" == "${REPO_ROOT}" ]]; then
    printf '%s\n' "${CONTAINER_REPO}"
  else
    printf '%s%s\n' "${CONTAINER_REPO}" "${host_path#"${REPO_ROOT}"}"
  fi
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi

require_cmd id
require_cmd docker
require_cmd python3

ATTESTED_WORKER_VERSION="$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "${APPLIANCE_DIR}/../Cargo.toml")"
if [[ -z "${ATTESTED_WORKER_VERSION}" ]]; then
  ATTESTED_WORKER_VERSION="$(awk -F '"' '/^\[workspace.package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "${REPO_ROOT}/Cargo.toml")"
fi
if [[ -z "${OUTPUT_DIR_INPUT}" ]]; then
  OUTPUT_DIR_INPUT="build/snp-attested-worker/${ATTESTED_WORKER_VERSION}"
fi

[[ -n "${KERNEL_IMAGE:-}" ]] || fail "KERNEL_IMAGE is required."
KERNEL_HOST="$(absolute_existing_file "${KERNEL_IMAGE}")"
OUTPUT_HOST="$(absolute_directory "${OUTPUT_DIR_INPUT}")"

mount_args=(
  --mount "type=bind,source=${REPO_ROOT},target=${CONTAINER_REPO}"
  --mount 'type=volume,source={cache-volume},target=/build-cache'
)

if path_within "${KERNEL_HOST}" "${REPO_ROOT}"; then
  KERNEL_CONTAINER="$(repo_container_path "${KERNEL_HOST}")"
else
  KERNEL_HOST_DIR="$(cd "$(dirname "${KERNEL_HOST}")" && pwd -P)"
  KERNEL_MOUNT="/workspace/primerouter-kernel"
  KERNEL_CONTAINER="${KERNEL_MOUNT}/$(basename "${KERNEL_HOST}")"
  mount_args+=(--mount "type=bind,source=${KERNEL_HOST_DIR},target=${KERNEL_MOUNT},readonly")
fi

if path_within "${OUTPUT_HOST}" "${REPO_ROOT}"; then
  OUTPUT_CONTAINER="$(repo_container_path "${OUTPUT_HOST}")"
else
  OUTPUT_MOUNT="/workspace/primerouter-output"
  OUTPUT_CONTAINER="${OUTPUT_MOUNT}"
  mount_args+=(--mount "type=bind,source=${OUTPUT_HOST},target=${OUTPUT_MOUNT}")
fi

env_args=(
  -e "HOME=/tmp"
  -e 'LC_ALL=C'
  -e 'TZ=UTC'
  -e "SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-0}"
  -e 'CARGO_INCREMENTAL=0'
  -e 'RUSTC_WRAPPER='
  -e 'RUSTC_WORKSPACE_WRAPPER='
  -e "RUSTFLAGS=--remap-path-prefix=${CONTAINER_REPO}=/primerouter/worker --remap-path-prefix=/build-cache=/primerouter/build"
  -e "CARGO_HOME=${CARGO_HOME_CONTAINER}"
  -e "CARGO_TARGET_DIR=${CARGO_TARGET_CONTAINER}"
  -e "KERNEL_IMAGE=${KERNEL_CONTAINER}"
  -e "OUTPUT_DIR=${OUTPUT_CONTAINER}"
  -e "RUST_TARGET=${RUST_TARGET}"
  -e "BUSYBOX=${CONTAINER_BUSYBOX}"
  -e "KERNEL_IMAGE_LAUNCH_PATH=${KERNEL_HOST}"
  -e "INITRAMFS_IMAGE_LAUNCH_PATH=${OUTPUT_HOST}/primerouter-snp-attested-worker.initramfs.cpio.gz"
  -e "MANIFEST_FILE_LAUNCH_PATH=${OUTPUT_HOST}/primerouter-snp-attested-worker.manifest.json"
)

if [[ -n "${KERNEL_CMDLINE:-}" ]]; then
  env_args+=(-e "KERNEL_CMDLINE=${KERNEL_CMDLINE}")
fi
if [[ -n "${SEV_SNP_VMPL:-}" ]]; then
  env_args+=(-e "SEV_SNP_VMPL=${SEV_SNP_VMPL}")
fi
if [[ -n "${ATTESTED_WORKER_BINARY:-}" ]]; then
  ATTESTED_WORKER_BINARY_HOST="$(absolute_existing_file "${ATTESTED_WORKER_BINARY}")"
  if path_within "${ATTESTED_WORKER_BINARY_HOST}" "${REPO_ROOT}"; then
    ATTESTED_WORKER_BINARY_CONTAINER="$(repo_container_path "${ATTESTED_WORKER_BINARY_HOST}")"
  else
    ATTESTED_WORKER_BINARY_HOST_DIR="$(cd "$(dirname "${ATTESTED_WORKER_BINARY_HOST}")" && pwd -P)"
    ATTESTED_WORKER_BINARY_MOUNT="/workspace/primerouter-attested-worker-binary"
    ATTESTED_WORKER_BINARY_CONTAINER="${ATTESTED_WORKER_BINARY_MOUNT}/$(basename "${ATTESTED_WORKER_BINARY_HOST}")"
    mount_args+=(--mount "type=bind,source=${ATTESTED_WORKER_BINARY_HOST_DIR},target=${ATTESTED_WORKER_BINARY_MOUNT},readonly")
  fi
  env_args+=(-e "ATTESTED_WORKER_BINARY=${ATTESTED_WORKER_BINARY_CONTAINER}")
fi

user_args=()
if ! is_true "${DOCKER_RUN_AS_ROOT:-false}"; then
  user_args=(--user "$(id -u):$(id -g)")
fi

if [[ -n "${DOCKER_EXISTING_BUILDER_ID:-}" ]]; then
  [[ "${DOCKER_EXISTING_BUILDER_ID}" =~ ^sha256:[0-9a-f]{64}$ ]] || fail "Pin a complete existing Docker image ID."
  inspected_id="$(docker image inspect --format '{{.Id}}' "${DOCKER_EXISTING_BUILDER_ID}")"
  inspected_platform="$(docker image inspect --format '{{.Os}}/{{.Architecture}}' "${DOCKER_EXISTING_BUILDER_ID}")"
  [[ "${inspected_id}" == "${DOCKER_EXISTING_BUILDER_ID}" && "${inspected_platform}" == "${DOCKER_PLATFORM}" ]] || fail "Existing builder ID/platform mismatch."
  DOCKER_IMAGE="${inspected_id}"
  log "Reusing pinned local builder ${DOCKER_IMAGE} (${inspected_platform})."
else
  log "Building Docker builder image ${DOCKER_IMAGE} for ${DOCKER_PLATFORM}."
  docker build \
    --platform "${DOCKER_PLATFORM}" \
    --build-arg "RUST_IMAGE=${DOCKER_RUST_IMAGE}" \
    -t "${DOCKER_IMAGE}" \
    -f "${DOCKERFILE}" \
    "${APPLIANCE_DIR}"
fi

log "Running appliance build in Docker."
builder_id="$(docker image inspect --format '{{.Id}}' "${DOCKER_IMAGE}")"
cache_args=(
  --source production --kind worker --target "${RUST_TARGET}" \
  --builder "${builder_id}" --variant snp-appliance --storage docker-volume
)
if ! is_true "${DOCKER_RUN_AS_ROOT:-false}"; then
  cache_args+=(--owner "$(id -u):$(id -g)")
fi
python3 "${PRIMEROUTER_BUILD_CACHE_SCRIPT:-${SCRIPT_DIR}/build-cache.py}" run "${cache_args[@]}" -- \
  docker run --rm \
  --pull=never \
  --platform "${DOCKER_PLATFORM}" \
  --workdir "${CONTAINER_REPO}" \
  "${user_args[@]}" \
  "${mount_args[@]}" \
  "${env_args[@]}" \
  "${builder_id}" \
  bash scripts/build-primerouter-snp-attested-worker-appliance.sh

if [[ -z "${ATTESTED_WORKER_BINARY:-}" ]]; then
  printf '%s\n' "${builder_id}" > "${OUTPUT_HOST}/rust-builder-image-id"
fi

log "Wrote Docker-built SNP Attested Worker appliance artifacts to ${OUTPUT_HOST}."
