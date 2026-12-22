# Worker 可复现构建

[English](BUILDING-WORKER.md) · [简体中文](BUILDING-WORKER.zh-CN.md) · [Русский](BUILDING-WORKER.ru.md) · [项目概览](../README.zh-CN.md)

相同的源码提交与完整构建输入必须产出相同的 Worker 可执行文件与统一内核镜像（UKI）。正式发行**只编译一次**，继续复用原有 Cargo 缓存，并对实际最终镜像执行测量。独立重建属于验证活动，不要求每次发布强制编译两遍，也不新增额外签名门槛。

验证某个公开发行的 Worker 版本时，请使用该版本记录的准确源码 commit、构建镜像、内核输入与打包配方进行重建，再将产出的 Worker ELF、initrd 与 UKI EFI 摘要与发行记录逐一比对，并将重算的 AMD SEV-SNP measurement 与经过验签的 TEE 注册表比对。请始终使用目标发行版本实际采用的配方；工具链、路径重映射或组装流程的变更会产生不同的输出字节。

## 固定输入

| 输入 | 必须明确的身份 |
| --- | --- |
| 源码 | 仓库完整 commit 与 `Cargo.lock` SHA-256 |
| Rust builder | 最终 `linux/amd64` 镜像 ID 及可取得的准确镜像字节，包含编译器、链接器和原生库（参考定义：[Dockerfile](../apps/primerouter-attested-worker/snp-appliance/Dockerfile)） |
| 编译 | Release profile、默认 feature 加 `transport-fingerprint`、固定源码/Cargo 路径与路径重映射参数 |
| UKI builder | 最终镜像身份、配套内核模块、不可变 OS 树及来源清单、CA 证书包、库、EFI stub、`cpio`/`gzip`/`ukify` |
| 内核 | 准确字节、SHA-256 与配套版本 |
| 测量 | 准确 OVMF、测量脚本及源码包、CPU 型号、vCPU 数量、QEMU 模式与 `0x1` guest features |
| 对照值 | 可信发布中的 UKI 摘要、注册表 measurement，以及对应发布记录的 ELF/initrd 摘要 |

仅固定基础镜像 digest 并不能锁定后续通过 `apt` 安装的软件包。请使用目标发行版本记录的最终 builder 镜像，并确保独立验证者能够取得相同镜像字节。

## 单次编译

准备 Git、带有 Python 3 的 POSIX 宿主和支持 `linux/amd64` 的 Docker。检出目标发行 commit，将发行输入放入当前 checkout 的 `target/release-inputs/`，在仓库根目录执行：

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

仓库内的 [Docker 包装入口](../scripts/build-primerouter-snp-attested-worker-appliance-docker.sh) 会复用当前目录中的缓存。Cargo 使用 `--locked`，编译固定 locale、时区、时间戳 epoch 与路径重映射，关闭编译器 wrapper，并保留默认 release feature。固定容器路径为 `/workspace/primerouter`、`/build-cache/cargo-home` 和 `/build-cache/target`。

## 单次组装 UKI

选定的 UKI builder 镜像必须已包含配套内核模块、`/opt/primerouter/os-source` 以及同级 `os-source-manifest.json`。Rust builder Dockerfile 不负责准备这套环境。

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

[UKI 组装器](../apps/primerouter-attested-worker/snp-appliance/build-uki.py) 会排序归档路径、固定时间戳与属主、规范 Worker 执行权限，使用 `cpio --reproducible` 与 `gzip -n -6`，并以 `SOURCE_DATE_EPOCH=0` 调用 `ukify`。受度量的内核命令行在该脚本中定义。组装请使用干净的输出目录，正常编译继续保留缓存。

产物位于 `target/rebuild/uki-build/`：`worker.initrd.cpio.gz`、`primerouter-worker.efi` 与 `manifest.json`。原始 appliance 脚本仅生成 initramfs，不生成最终 EFI。采用不可变 runtime 组装路径的发行版本必须沿用相同路径与准确基础 UKI，不同配方的输出不可互换。

## 独立核验

将重建产物与独立核验过的发行记录逐一比对：

```sh
shasum -a 256 \
  target/rebuild/appliance/root/usr/local/bin/primerouter-attested-worker \
  target/rebuild/uki-build/worker.initrd.cpio.gz \
  target/rebuild/uki-build/primerouter-worker.efi
```

manifest 记录了 `initrdSha256`、`ukiSha256`，ELF 摘要位于 `files["usr/local/bin/primerouter-attested-worker"]`。仅本地 manifest 自洽不能证明与正式发行产物一致。

将该版本的测量脚本与同级 `sevsnpmeasure/` 包放入 `target/release-inputs/` 并准备好对应的 Python 环境，重算 AMD SEV-SNP 启动测量值：

```sh
python3 target/release-inputs/sev-snp-measure.py --mode snp \
  --vcpu-type '<release-cpu-type>' --vcpus '<release-vcpu-count>' \
  --vmm-type QEMU --guest-features 0x1 \
  --ovmf target/release-inputs/ovmf.fd \
  --kernel target/rebuild/uki-build/primerouter-worker.efi
```

计算结果必须与已验签 TEE 注册表中的 measurement 完全一致。请核对真实摘要与测量值；若存在差异，应追查源码、builder 镜像、依赖、路径、文件元数据或 VM 参数，不能仅凭编译通过判定复现成功。

核验用于确认该发行配方能够复现对应产物，不要求后续每次发布重复编译两遍；工具链或打包流程变更后应重新核验。重建与比对无需任何签名私钥，运行期凭据也不属于公开构建输入。
