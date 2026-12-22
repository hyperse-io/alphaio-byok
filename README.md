# AlphaIO BYOK

<img align="right" src="./apps/desktop/assets/icon.svg" width="72" alt="">

在 **Grok Build**（原 Cursor）里直连你自己的模型 API。添加供应商后即可在编辑器的模型选择器里选中它，直接开始对话。

支持 **OpenAI Chat Completions**、**OpenAI Responses**、**Anthropic Messages** 和 **Gemini GenerateContent** 四种对话协议。

**[下载桌面版](https://github.com/hyperse-io/alphaio-byok/releases/latest)** · [仓库](https://github.com/hyperse-io/alphaio-byok) · [简体中文详版](./README-CN.md)

> 由 [Hyperse](https://github.com/hyperse-io) / AlphaIO 维护。非官方项目，与 Cursor / Anysphere 无关。

---

## 为什么需要它

Cursor / Grok Build 的 Agent 循环运行在**官方云端后端**。即使你在设置里填了「Override OpenAI Base URL」，编辑器也只是把 `{ apiKey, baseUrl }` 打包上传到 `api2.cursor.sh`，由**美国服务器**代你请求你的模型。

实际后果：

| 指标 | 经云端代转 | 本地直连 |
| --- | --- | --- |
| 首次 token 延迟 | 数秒至数十秒 | 数十毫秒 |
| 稳定性 | 跨境链路抖动 | 取决于本地网络 |
| 服务端看到的来源 IP | 美国 | 你的真实 IP |

AlphaIO BYOK 在**本机**拦截这类请求，改为**由你的电脑直接连接**你配置的模型 API。

## 工作原理

```
Grok Build ──HTTPS──> api2.cursor.sh
                          │
                          │（仅 *.cursor.sh 被解密）
                          ▼
                   AlphaIO BYOK 本地代理
                          │
          ┌───────────────┴───────────────┐
          │                               │
   命中白名单的推理请求              其他请求
          │                               │
          ▼                               ▼
   你配置的模型 API               原样隧道转发（不解密）
```

**拦截范围严格受限**：只解密 `*.cursor.sh` 的 HTTPS 流量，且只有白名单内的推理请求会转到本地服务。其他所有主机的流量**只做 TCP 隧道转发，不解密**——这也是它不会拖慢整机网络的原因。

## 安装

从 [Releases](https://github.com/hyperse-io/alphaio-byok/releases/latest) 下载对应平台压缩包（文件名形如 `AlphaIO-BYOK-<version>-<platform>.*`），解压后打开 **AlphaIO BYOK**。发布版无需安装 Rust 或 NSH。

- **macOS 14+**：Apple 芯片选 `macos-aarch64`，Intel 芯片选 `macos-x86_64`。应用采用 ad hoc 签名、未经 Apple 公证，首次打开时 Gatekeeper 可能要求确认。
- **Windows 10 1809+**：选 `windows-x86_64`。
- **Linux**：按架构选择，需要 GTK 4.14+ 与 glibc 2.39+（例如 Ubuntu 24.04）。

## 快速上手

1. **添加模型** —— 打开「供应商 → 添加供应商」，填写名称、Base URL 和 API Key。点「获取模型」勾选，或手动输入模型 ID；协议不确定可点「检测协议」。

2. **信任本地 CA** —— 点击侧栏底部的状态卡，选择「初始化 CA」，再点「安装本地 CA…」。核对命令后在终端执行，回到应用刷新状态。**应用不会代你执行命令，也不会索要管理员密码。**

3. **开启接管** —— CA 就绪后打开状态卡上的接管开关。应用会向编辑器的 `settings.json` 写入一条**托管代理配置**。在接管详情中点「带代理启动 Cursor」，让后台 Agent 进程也走本地代理。

4. **验证首次调用** —— 在 Grok Build 的模型选择器里选中刚添加的模型，发一条消息。回到「调用详细」查看实际调用的模型与完成状态。

> 若模型选择器里没有该模型，请确认供应商、密钥、模型三者都已启用。

## 关闭与清理

关闭侧栏的接管开关即可。应用会**先移除自己写入的本地回环代理配置，再停止代理**；清理过程不会触碰其他代理设置。

## 数据位置

发布版使用 `~/.alphaio-byok/`（开发版为 `~/.alphaio-byok-dev/`，两者隔离）。

| 文件 | 内容 | 是否敏感 |
| --- | --- | --- |
| `providers.json` | 供应商配置与密钥 | **是，勿分享** |
| `ca/` | 本地 CA 证书与私钥 | **是，勿分享** |
| `calls.db` | 调用记录 | 开启详细记录后正文可能入库 |

## 从源码构建

需要 [rustup](https://rustup.rs/) 与 [NSH CLI 0.10.0](https://github.com/longbridge/nsh/releases/tag/v0.10.0)。仓库通过 `rust-toolchain.toml` 固定 Rust 1.100.1。

```sh
git clone https://github.com/hyperse-io/alphaio-byok.git
cd alphaio-byok/apps/desktop
nsh run
```

打包：

```sh
cd apps/desktop
nsh package --target macos --sign -   # 本机平台；其他平台用 --target linux / windows
```

## 开发

```sh
cargo check --workspace          # 类型检查
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
node scripts/sync-icons.mjs      # 同步界面图标
node scripts/preflight-release.mjs
```

更多约定见 [AGENTS.md](./AGENTS.md)。

## 许可

[MIT License](./LICENSE) · [第三方许可声明](./THIRD-PARTY-LICENSES.md) · [安全披露](./SECURITY.md)

本仓库由 AlphaIO 在上游开源工作基础上维护；接管链路等组件的原始许可见 [THIRD-PARTY-LICENSES.md](./THIRD-PARTY-LICENSES.md)。
