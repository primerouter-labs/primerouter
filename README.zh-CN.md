<div align="center">

<img src="assets/primerouter-mark.png" width="96" height="96" alt="PrimeRouter">

<h1>PrimeRouter</h1>

<p><strong>平台看不到代码明文、偷不走供号凭据、也无法偷换模型的 LLM API 路由网络与供需市场。</strong></p>

<p><code>Apache-2.0</code> &nbsp;·&nbsp; <code>Rust 2024</code> &nbsp;·&nbsp; <code>AMD SEV-SNP</code> &nbsp;·&nbsp; <code>Noise E2EE</code> &nbsp;·&nbsp; <code>Tauri v2</code></p>

<p>
  <a href="https://primerouter.com">官网</a> ·
  <a href="https://primerouter.com/zh/docs">文档</a> ·
  <a href="https://primerouter.com/zh/primerouter/downloads">下载中心</a> ·
  <a href="SECURITY.md">安全策略</a>
</p>

<p><a href="https://github.com/primerouter-labs/primerouter">English</a> · <strong>简体中文</strong> · <a href="README.ru.md">Русский</a></p>

</div>

---

## PrimeRouter 是什么？

PrimeRouter 是一个面向开发者与 AI 编程工具的双边大模型路由网络：

- **对模型使用者**：在本机运行一个轻量本地网关（`http://127.0.0.1:18000`），直接把 **Codex**、**Claude Code**、**Claude Desktop** 或任意兼容 OpenAI / Anthropic 协议的工具与 SDK 接进来，按自己设定的价格倍率上限自动匹配多渠道模型。
- **对账号供应方（伙伴）**：把闲置的 API Key 或官方订阅额度接入公开市场或邀请制私有房间，自定义报价倍率、并发与风控阈值，按实际用量自动结算收益。

本仓库开源的是其中所有涉及信任与安全边界的核心代码：**User Client（用户端）**、**Partner Client（伙伴端）**、**Attested Worker（可信执行节点）**，以及共用的 **Core** 和 **Contracts** crate。

## 为什么要做成这样？

普通的大模型中转站都在运营方自己的服务器上解密 HTTPS。只要请求和响应在服务器内存里落过一次明文，外面就根本无从核实：运营方有没有偷留你的代码和提示词？有没有把你付旗舰价的请求偷偷换成了便宜模型，或者把付费通道混成免费号？供号方把 Token 交上去，怎么确定平台不会私下挪用？就算把服务端代码发到 GitHub，也没法证明线上此刻跑的就是同一份编译产物。

PrimeRouter 的做法是把**业务调度**和**明文执行**彻底拆开：

1. **Worker 跑在 AMD SEV-SNP 硬件加密虚拟机里**：生产 Worker 以可复现构建的 Unified Kernel Image（UKI）启动，运行内存由 CPU 硬件实时加密隔离，宿主机和平台管理员都读不到也改不了。
2. **本地客户端先验真，再发数据**：Claude Code 或网页本身没法替你校验远程硬件证明，所以验证必须在你自己的电脑上完成。User Client 和 Partner Client 会先核对已签名的 TEE 注册表与 Worker 硬件远程证明，确认无误后才建立 Noise 端到端加密通道。
3. **Relay 全程只转密文**：路由、比价、限流和账单结算都在 Relay 完成，但它拿不到会话解密密钥，既看不到用户的提示词与回复，也碰不到供号方的明文凭据。
4. **用量收据由开源 Worker 直接签名**：Worker 宿主直接从上游真实响应里提取实际模型、等级与 Token 用量并签名，客户端可以在本地验签留存，防止掺假或虚报用量。

### 与常见方案对比

| 维度 | 自建转发 / 账号代理工具 | 传统聚合网关 / API 中转站 | **PrimeRouter** |
| --- | --- | --- | --- |
| 接入方式 | 自备账号、自建服务器维护 | 填 URL + Key 即用 | 运行轻量本机客户端（桌面 / CLI / Docker） |
| 多渠道供需撮合与冗余 | 无（仅自用或私下分号） | 有 | 有（公开市场 + 私有房间） |
| 运营方能否看到代码与提示词 | 不适用（自建自看） | **能**（服务端明文解密） | **不能**（本机 ↔ SEV-SNP Worker 端到端加密） |
| 能否验证未偷换模型 / 混渠道 | 自控 | **不能**（黑盒） | **能**（可复现 UKI 硬件证明 + 开源 Worker 签名收据） |
| 供号凭据隔离 | 存在自己服务器 | 交明文给运营方 | 仅加密进入 SEV-SNP 内存，Relay 不可见 |
| 主要代价 / 权衡 | 养号与运维成本自担 | 需完全信任运营方 | 需要运行本地客户端（`127.0.0.1:18000`） |

## 系统架构与信任边界

<img src="assets/architecture-zh-CN.svg" alt="PrimeRouter 系统架构与信任边界" width="100%">

| 组件 | 开源状态 | 能否看到请求/响应明文 | 能否看到供应账号凭据 | 职责 |
| --- | --- | --- | --- | --- |
| **User Client** | 开源（本仓库） | 能（用户本机） | 否 | 本地 OpenAI/Anthropic 网关、TEE 远程证明校验、Noise 端到端加密、收据验签 |
| **Partner Client** | 开源（本仓库） | 否 | 能（伙伴本机） | 账号管理、官方本机 CLI 凭据同步、向验真后的 Worker 加密下发凭据 |
| **Attested Worker（宿主）** | 开源（本仓库，可复现 UKI） | 能（仅限 SEV-SNP 加密内存） | 能（仅限 SEV-SNP 内存） | 端到端加密终结、凭据隔离、上游出站、输入审核、权威计量与收据签名 |
| **Relay** | 私有服务 | **否**（仅转发密文） | **否** | 鉴权、路由与比价、配额与结算、签名注册表及配置下发 |
| **WASM 兼容模块** | 私有（Worker 沙箱加载） | 仅在 Worker 沙箱内 | **否**（宿主隔离） | 协议转换与上游请求整形，无法读取原始凭据或伪造签名收据 |
| **CPA Sidecar（仅 `kiro_cpa`）** | 开源（[`primerouter-cpa`](https://github.com/primerouter-labs/primerouter-cpa)） | 仅 Kiro 渠道（SNP 内存） | 仅 Kiro 凭据（SNP 内存，不落盘） | 同 TEE 内降权运行的 Go 进程，经 Worker 桥接出站并由 Worker 签名证明 SHA-256（细节见 [SECURITY.md](SECURITY.md)） |
| **模型供应商** | 外部服务 | 能（执行实际推理） | 通过上游认证 | 最终模型推理 |

### 已知局限与未开源部分

为了不掩盖真实边界，这里把目前未开源的模块和权衡直接写清楚：

- **WASM 兼容模块暂未开源：** 上游模型接口、流式事件格式与编程 Agent 协议变动极快；而生产 Worker 运行在纯加密 TEE 内存中（无落盘持久化），每次重启都会清空内存凭据并需要在线的 Partner Client 重新上传。把跨协议转换、请求整形与会话适配放到可热更新的 WASM 模块里，是为了在不重启 Worker、不变更 TEE 测量值的前提下极速适配上游变化。
  - *真实局限：* 因为这块暂未开源，外部无法审计 WASM 内部的协议转换与整形代码，且它在 Worker 沙箱内确实会接触到请求和响应正文。
  - *开源代码仍保住的底线：* 开源 Worker 宿主对 WASM 做了严格沙箱隔离——**无网络权限、无磁盘权限、永远拿不到供号凭据**，无法换号或偷换模型，也**无法伪造用量收据**（真实上游模型、等级与 Token 用量由开源 Worker 宿主直接解析上游原始响应并签名）。同时，因为 **User Client** 完全开源，你可以直接审阅甚至自行修改、编译客户端源码，将每次请求的模型响应与签名收据完整记录在本地核验。详见 [WASM 兼容层说明](https://primerouter.com/zh/docs/wasm-compatibility-layer)。
- **Relay 调度服务未开源：** 鉴权、路由、比价、限流与账单结算运行在私有 Relay 上，但它不持有 E2EE 会话密钥，全程只转发密文与路由/计费元数据，看不到提示词明文和供号凭据。
- **必须运行本地客户端：** 硬件远程证明和 Noise 端到端加密必须落在你自己的机器上完成，无法像普通中转站那样只填一个远端 URL + Key，需要在本机运行轻量的 User Client / Partner Client。
- **上游模型厂商仍可见明文：** 端到端加密防的是中转层（Relay）偷看，最终承接推理的上游模型厂商本身依然会收到输入并返回结果。

## 快速开始

### 使用模型（User Client）

1. 前往 [primerouter.com/zh/primerouter/downloads](https://primerouter.com/zh/primerouter/downloads) 下载 **User Client**（桌面托盘版、独立命令行 `primerouter-cli serve` 或 [Docker / Docker Compose](deploy/docker-compose/README.md)）。
2. 在网站创建 **Platform User Key**，登录 User Client 并保存路由策略（默认监听 `http://127.0.0.1:18000`）。客户端不会接管系统全局流量，只处理主动发往这个本地地址的请求。
3. 在 User Client 打开 **本机 Agent**，一键连接 **Codex**、**Claude Code** 或 **Claude Desktop**（自动写入仅供本机使用的内部连接凭据，也支持独立启动隔离版 Codex App / Claude Code，不影响原有官方登录），也可以用 Platform User Key 将任意兼容工具 / SDK 手动指向本地地址：
   - OpenAI SDK / Codex：`http://127.0.0.1:18000/v1`（支持 Chat Completions、Responses、Responses WebSocket、Models、图像接口）
   - Claude Code / Anthropic SDK：`http://127.0.0.1:18000`（`/v1/messages`）

```sh
curl http://127.0.0.1:18000/v1/responses \
  -H "Authorization: Bearer YOUR_PLATFORM_USER_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"YOUR_AVAILABLE_MODEL","input":"Reply only OK","stream":false}'
```

### 供号接入（Partner Client）

1. 安装 **Partner Client**（桌面版、独立命令行 `primerouter-partner-cli`，默认监听 `http://127.0.0.1:18090`，或 [Docker / Docker Compose](deploy/docker-compose/README.md)），使用 Partner API Key 登录。
2. 导入托管账号或同步本机官方 CLI 登录态；客户端在本地验证 Worker 身份后，将凭据端到端加密送入 Worker 内存。
3. 配好报价倍率、并发与风控保护、以及供应范围（公开市场或私有房间），开启调度即可。

完整使用指南见 [primerouter.com/zh/docs](https://primerouter.com/zh/docs)。

## 独立核验

- **复现并比对 Worker 镜像**：按 [docs/BUILDING-WORKER.zh-CN.md](docs/BUILDING-WORKER.zh-CN.md) 用发行版固定输入重建 Worker ELF、initrd 与 UKI EFI，重算 AMD SEV-SNP 启动测量值并与已签名的 TEE 注册表比对。
- **直接审阅核心信任与加密代码**：
  - TEE 注册表验签：[`crates/primerouter-trust/src/tee_registry.rs`](crates/primerouter-trust/src/tee_registry.rs)
  - AMD SEV-SNP 远程证明：[`crates/primerouter-trust/src/attestation.rs`](crates/primerouter-trust/src/attestation.rs)
  - Noise 端到端加密：[`crates/primerouter-trust/src/crypto.rs`](crates/primerouter-trust/src/crypto.rs)
  - 签名用量收据：[`crates/primerouter-trust/src/receipt.rs`](crates/primerouter-trust/src/receipt.rs)
- **校验官方客户端安装包**：对照同级 `<package>.artifact.json` 核对文件体积与 SHA-256，并用 [`resources/client-release-signing-public.b64`](resources/client-release-signing-public.b64) 验证 Ed25519 签名（更新器实现在 [`crates/primerouter-update/src/lib.rs`](crates/primerouter-update/src/lib.rs)）。

## 仓库目录

| 目录 | 说明 |
| --- | --- |
| [`apps/`](apps/) | **User Client**、**Partner Client**、**User/Partner Desktop**（Tauri v2）与 **Attested Worker**（含 AMD SEV-SNP appliance 打包） |
| [`crates/`](crates/) | 共用 **Core**（`primerouter-core`、`primerouter-trust`、`primerouter-transport`、`primerouter-public-api`、`primerouter-compat-runtime`）、**Contracts**（`primerouter-compat-contract`、`primerouter-proto`、`primerouter-error-contract`、`primerouter-error-derive`）与 **Client** crate（`primerouter-agent-context`、`primerouter-desktop-shell`、`primerouter-maintenance`、`primerouter-operations`、`primerouter-update`） |
| [`proto/`](proto/) | Relay 与 Worker 通信的版本化 Protobuf 定义 |
| [`vendor/`](vendor/) | 传输层使用的第三方源码补丁（`btls-sys`、`hyper`） |
| [`deploy/`](deploy/) | 客户端 Docker Compose 模板与 Worker 遥测/发行示例 |
| [`resources/`](resources/) | 内置的客户端发行 Ed25519 公钥 |
| [`scripts/`](scripts/) | 客户端打包、Worker Docker appliance 构建与 Protobuf 生成脚本 |
| [`docs/`](docs/) | [架构与安全审计导读](docs/ARCHITECTURE.md) 与 [Worker 可复现构建指南](docs/BUILDING-WORKER.zh-CN.md) |

## 从源码构建

**环境要求**：Rust 1.95（Edition 2024）及 `wasm32-unknown-unknown` 目标（`rustup target add wasm32-unknown-unknown`）、Node.js 22 与 `npm`、Git、本机 C/C++ 工具链、`cmake`、`clang`/`libclang` 以及 OpenSSL 开发头文件。打包桌面端另需 [Tauri v2 依赖](https://v2.tauri.app/start/prerequisites/) 与 `tauri-cli` v2。

### 编译检查

```sh
# 完整检查（含 Tauri 桌面端，适用于 macOS 或已装 GTK/WebKitGTK 的 Linux）
cargo check --locked --workspace --all-targets
```

<details>
<summary>无桌面环境检查（仅检查 CLI 客户端、Worker 及公共 crate）</summary>

```sh
cargo check --locked \
  -p primerouter-compat-contract -p primerouter-error-contract -p primerouter-error-derive -p primerouter-proto \
  -p primerouter-compat-runtime -p primerouter-core -p primerouter-public-api -p primerouter-transport -p primerouter-trust \
  -p primerouter-agent-context -p primerouter-maintenance -p primerouter-operations -p primerouter-update \
  -p primerouter-user-client -p primerouter-partner-client \
  -p primerouter-attested-worker --all-targets
```

</details>

### 构建独立客户端二进制

```sh
rustup target add wasm32-unknown-unknown
npm ci --prefix apps/primerouter-user-client/web && npm run build --prefix apps/primerouter-user-client/web
npm ci --prefix apps/primerouter-partner-client/web && npm run build --prefix apps/primerouter-partner-client/web
cargo build --locked --profile client-release -p primerouter-user-client -p primerouter-partner-client
```

产物输出在 `target/client-release/`（Windows 下为 `.exe`）。如需打桌面安装包，执行 `cargo install --locked tauri-cli --version '^2'` 后，在 `apps/primerouter-user-desktop/` 或 `apps/primerouter-partner-desktop/` 内运行 `cargo tauri build -- --profile client-release`。

### 校验 Protobuf 生成一致

```sh
cargo install --locked protoc-gen-prost@0.4.0 protoc-gen-tonic@0.4.0
bash scripts/generate-rust-proto.sh
git diff --exit-code -- crates/primerouter-proto/src/generated/
```

Linux/amd64 Worker UKI 的可复现构建与 AMD SEV-SNP measurement 核验步骤见 [docs/BUILDING-WORKER.zh-CN.md](docs/BUILDING-WORKER.zh-CN.md)。

## 许可证与安全

- 本项目基于 [Apache-2.0](LICENSE) 许可开源；[`vendor/`](vendor/) 中的第三方库保留各自许可证。
- 威胁模型、核验步骤与私有漏洞反馈渠道见 [SECURITY.md](SECURITY.md)。
- 贡献方式见 [CONTRIBUTING.md](CONTRIBUTING.md)。
