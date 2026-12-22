# Reproducible Worker Builds

[English](BUILDING-WORKER.md) · [简体中文](BUILDING-WORKER.zh-CN.md) · [Русский](BUILDING-WORKER.ru.md) · [Overview](../README.md)

The same source commit and complete build inputs must produce the same Worker executable and Unified Kernel Image (UKI). Official releases compile **once**, reuse the existing Cargo cache, and measure the actual final image. Independent reconstruction is a separate verification activity; there is no mandatory second build or extra signing gate.

To verify a published Worker release, reproduce it using that release's exact source commit, builder images, kernel inputs, and packaging recipe. Then compare the resulting Worker ELF, initrd, and UKI EFI digests against the release records, and compare the recomputed AMD SEV-SNP measurement against the authenticated TEE registry. Use the exact recipe of the release you are verifying; changes to the toolchain, path remapping, or assembly path produce different output bytes.

## Fixed Inputs

| Input | Required identity |
| --- | --- |
| Source | Full repository commit and `Cargo.lock` SHA-256 |
| Rust builder | Final `linux/amd64` image ID and access to those exact image bytes, including compiler, linker, and native libraries (reference definition: [Dockerfile](../apps/primerouter-attested-worker/snp-appliance/Dockerfile)) |
| Compilation | Release profile, default features plus `transport-fingerprint`, fixed source/Cargo paths, and path-remapping flags |
| UKI builder | Final image identity, matching kernel modules, immutable OS tree and source manifest, CA bundle, libraries, EFI stub, `cpio`/`gzip`/`ukify` |
| Kernel | Exact bytes, SHA-256, and matching version |
| Measurement | Exact OVMF, measurement script/package, CPU type, vCPU count, QEMU mode, and guest features `0x1` |
| Reference | Authenticated release UKI hash and registry measurement; ELF/initrd hashes from matching release records |

A base-image digest alone does not pin packages installed later by `apt`. Use the final builder image recorded for the selected release and ensure those exact image bytes are available to independent builders.

## Compile Once

Use Git, a POSIX host with Python 3, and Docker supporting `linux/amd64`. Check out the selected release commit, place the release inputs under `target/release-inputs/`, and run from the repository root:

```sh
WORKER_RUST_BUILDER='sha256:<final-rust-builder-id>'
WORKER_UKI_BUILDER='sha256:<final-uki-builder-id>'
WORKER_KERNEL_VERSION='<release-kernel-version>'

DOCKER_EXISTING_BUILDER_ID="$WORKER_RUST_BUILDER" \
KERNEL_IMAGE="$PWD/target/release-inputs/kernel" \
OUTPUT_DIR="$PWD/target/rebuild/appliance" \
SOURCE_DATE_EPOCH=0 \
bash scripts/build-primerouter-snp-attested-worker-appliance-docker.sh
```

The [Docker wrapper](../scripts/build-primerouter-snp-attested-worker-appliance-docker.sh) reuses its existing cache entry inside the checkout. Cargo runs with `--locked`; compilation fixes locale, timezone, epoch, and path remapping, disables compiler wrappers, and preserves default release features. Fixed container paths are `/workspace/primerouter`, `/build-cache/cargo-home`, and `/build-cache/target`.

## Assemble the UKI Once

The selected UKI builder image must already contain matching kernel modules and `/opt/primerouter/os-source` with its sibling `os-source-manifest.json`. The Rust builder Dockerfile does not prepare that environment.

```sh
docker run --rm --pull=never --platform linux/amd64 --network none \
  --mount "type=bind,source=$PWD,target=/source/primerouter,readonly" \
  --mount "type=bind,source=$PWD/target/rebuild/appliance,target=/appliance,readonly" \
  --mount "type=bind,source=$PWD/target/release-inputs,target=/kernel,readonly" \
  --mount "type=bind,source=$PWD/target/rebuild,target=/output" \
  "$WORKER_UKI_BUILDER" python3 \
  /source/primerouter/apps/primerouter-attested-worker/snp-appliance/build-uki.py \
  --worker-binary /appliance/root/usr/local/bin/primerouter-attested-worker \
  --kernel /kernel/kernel --kernel-version "$WORKER_KERNEL_VERSION" \
  --os-root /opt/primerouter/os-source --output /output/uki-build
```

The [UKI assembler](../apps/primerouter-attested-worker/snp-appliance/build-uki.py) sorts archive paths, fixes timestamps and ownership, normalizes the Worker executable mode, uses `cpio --reproducible` and `gzip -n -6`, and invokes `ukify` with `SOURCE_DATE_EPOCH=0`. The measured kernel command line is defined in that script. Use a fresh packaging output directory while normal compilation retains its cache.

Outputs under `target/rebuild/uki-build/`: `worker.initrd.cpio.gz`, `primerouter-worker.efi`, and `manifest.json`. The raw appliance script produces an initramfs, not the final EFI image. Releases that use the immutable-runtime assembly path must use that same path and exact base UKI; outputs from different assembly recipes are not interchangeable.

## Independent Verification

Compare the reconstructed artifacts against the independently verified release records:

```sh
shasum -a 256 \
  target/rebuild/appliance/root/usr/local/bin/primerouter-attested-worker \
  target/rebuild/uki-build/worker.initrd.cpio.gz \
  target/rebuild/uki-build/primerouter-worker.efi
```

The manifest records `initrdSha256`, `ukiSha256`, and the ELF digest at `files["usr/local/bin/primerouter-attested-worker"]`. A self-consistent local manifest alone does not establish a match with an official release.

Place the release's measurement script and sibling `sevsnpmeasure/` package under `target/release-inputs/` with their required Python environment, then compute the AMD SEV-SNP launch measurement:

```sh
python3 target/release-inputs/sev-snp-measure.py --mode snp \
  --vcpu-type '<release-cpu-type>' --vcpus '<release-vcpu-count>' \
  --vmm-type QEMU --guest-features 0x1 \
  --ovmf target/release-inputs/ovmf.fd \
  --kernel target/rebuild/uki-build/primerouter-worker.efi
```

The computed measurement must equal the measurement published in the authenticated TEE registry. Compare the actual hashes and measurement; investigate any difference in source, builder image, dependencies, paths, file metadata, or VM inputs. Build completion alone is insufficient.

Verification confirms that a release's published inputs reproduce its measured artifact; it does not require compiling every release twice. Toolchain or packaging changes require re-verification. Signing private keys are never needed for rebuilding or comparison, and runtime secrets never belong in public build inputs.
