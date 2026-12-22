# nsh 0.10.0 升级记录

状态：**已实施**（2026-12-22）。从 nsh 0.9.0（CLI + `nsh-*` crate）升到 **0.10.0**。

0.10.0 是自 v0.9.0 起 **854 个 PR** 的版本，重点是共享页面转场、跨视图拖放、`linkedSignal`、异步 `computed` / `<Loading>`、扩展包、界面缩放与 WebGPU 等。破坏性变更里，本应用实际需要改的是**打包签名**：`nsh package --target macos` 只在传 `--sign` 时签名并写 updater 归档。其余 Rust / TSX 破坏性变更经 `cargo check`、`cargo clippy`、`nsh check` 与 `nsh test` 验证，本应用**不需要改 Rust 或 TSX 业务代码**。

上游参照：[nsh v0.10.0](https://github.com/longbridge/nsh/releases/tag/v0.10.0) 的发行说明与 `nsh-core` / `nsh-base` / `nsh-macros` 的 0.9.0 → 0.10.0 源码对照。

## 1. 版本钉：一处来源，多处一致

`nsh` 每次运行都会把 `.nsh/rust/` 里的 crate 改写成 CLI 自己的版本，所以 CLI、`Cargo.toml`、生成的 `.nsh/rust`、CI 必须是同一个版本，否则只有部分 runner 被重定向。

| 位置 | 0.9.0 | 0.10.0 | 原因 |
|---|---|---|---|
| `apps/desktop/Cargo.toml` 的 `nsh-core` / `nsh-base` | `"=0.9.0"` | `"=0.10.0"`（精确） | 精确钉住，整棵 nsh 依赖树同版本 |
| `Cargo.lock` 的 `nsh-core` / `nsh-base` / `nsh-macros` | 0.9.0 | 0.10.0 / 0.10.0 / 0.10.1 | Dependabot 的 nsh 分组更新；`nsh-testing` 拉入 `quickjs-jit 0.15.0` |
| `.nsh/rust/Cargo.lock` 的全部 `nsh-*` | 0.9.0 | 0.10.0 | `nsh check` 按 CLI 版本重写生成 workspace；`.nsh/` 不提交 |
| `ci.yml` / `release.yml` 的 `NSH_VERSION` | 0.9.0 | 0.10.0 | 同上；缓存 key 里带 `NSH_VERSION`，自动失效 |
| 工作区 `rust-version` | 1.97 | 1.97 | 0.10.0 的 crate 的 `rust-version` 仍是 1.97，MSRV 未变（本机与 CI 仍跑 1.100.1） |
| `.github/scripts/check-release.mjs` | 校验 `nsh-core` 与 workflow 三方一致 | 不变 | 正则本来就接受 `=`；`node .github/scripts/check-release.mjs` 通过 |
| `README.md` / `README-CN.md` / `apps/desktop/README.md` / `docs/GITHUB_CI.md` / `AGENTS.md` | 0.9.0 / 旧打包命令 | 0.10.0 / 带 `--sign -` 的 macOS 打包命令 | 文案跟随 CLI 版本与打包行为 |
| `App.test.tsx` 的 `shellInfo` mock | `nshVersion: "0.9.0"` | `"0.10.0"` | 三处 `shellInfo` fixture 与真实运行的版本一致 |

## 2. 0.10.0 的破坏性变更与本应用

| 0.10.0 破坏性变更 | 本应用 | 结论 |
|---|---|---|
| `nsh package --target macos` 只在传 `--sign` 时签名；不加时不写 updater 归档 | `.github/actions/package-desktop/action.yml` 为 macOS 追加 `--sign -`（保持 ad hoc 签名）；`package-with-capture.mjs`、README / AGENTS / GITHUB_CI 的命令同步更新 | **已处理**。不传 `--sign -` 时五平台发布清单会缺 macOS 归档 |
| `Combobox` / `Slider` 的 `ref` 改为组件 ref（`.node` 才是宿主视图） | 未使用 `Combobox` / `Slider` | 不受影响 |
| wgpu 30；`nsh_updater` / `nsh_package` / `nsh_engine` 的 Rust API 变化 | 应用 crate 不直接引用这些 crate；更新走 TSX 的 `nsh/updater` | 不受影响 |
| Rust 枚举/结构体新增成员（`ScreenAnimation::Shared`、新 `EventKind`、`Key::PrintScreen`、`Op::CreateTemplate`、`VerticalAlign`、`WindowLevel` 非穷尽、`Environment` / `ScrollBehavior` 等） | 只导出 `#[class]` / `#[module]` / `#[component]`，没有穷尽匹配这些类型 | 不受影响；`cargo check` / `clippy` 通过 |
| 主题 token 驱动 Tailwind 档位（`radius-<step>`、`text-<step>` 等） | `theme.json` 的 `theme` 只有 `radius` / `radius-lg` / `radius-inset`，没有 `radius-sm` 等档位；应用未使用 `rounded-lg` | 不受影响 |
| 选中颜色透明度、事件与焦点顺序（事件处理函数内所有写入合并成一次 effect；焦点退出先于进入） | 事件处理函数不依赖“每次写入立刻跑 effect”；`nsh test` 的 556 项 TSX 测试全过 | 不受影响 |
| 更严格的样式值校验与静态 `class` 检查 | `nsh check` / `nsh build` 无样式或 class 告警 | 不受影响 |
| JS 引擎升级 quickjs-jit 0.15.0（旧字节码重建，OOM/内部错误不再可被 JS 捕获） | 由 NSH 重建字节码，应用无捕获引擎内部错误的代码 | 不受影响 |
| 测试：`app.type` / `app.clear` / `app.submit` 保持输入模态 | 现有测试未依赖它们切换成键盘模态，无需改写 | 不受影响 |
| 其他行为变化（根 `nav.pop()` 不触发 `onChange`、`LayoutAnimation` 回调时机、弹窗面板等） | 未使用 `nav.pop()` / `LayoutAnimation`；`nsh test` 通过 | 不受影响 |

不变量：**macOS 发布打包必须显式带 `--sign -`（或真实证书）**，否则 `nsh package` 不写 updater 归档；本地 ad hoc 签名继续用 `-`。

## 3. 技能同步

`.agents/skills/nsh` 与 `.agents/skills/nsh-design-guides` 按 [nsh-upgrade](../../.agents/skills/nsh-upgrade/SKILL.md) 从 tag `v0.10.0` 整体替换（`rsync --delete`，`diff -rq` 为空）。相对 0.9.0 的实质变化：

| 主题 | 变化 |
|---|---|
| 升级流程 | 升级项目前先读目标版本之间所有 Breaking Changes（`nsh.dev/releases/upgrade` 或 release notes） |
| 工具链 | `nsh check --format json` 输出单个 JSON 文档，便于读取 `code` / `file` / `line` / `column` |
| 打包 | 明确 macOS / iOS 只有 `--sign` 才签名；`--sign -` 为 ad hoc；不加 `--sign` 不写 updater 归档 |
| TSX 响应式 | 事件处理函数统一批处理（effect 在处理函数返回后只跑一次）；区分不同种类的列表行用 `computed` 分支 |
| TSX 异步 | 新增 `computed(async …)` 与 `<Loading>` 边界；`linkedSignal` 用于可被用户覆盖的派生值 |
| 检查 | 静态 `class` 的未知类名由 `nsh check` / `nsh build` / `nsh run` 报 `warn` |
| 移动端 | iOS 真机 `nsh run --device` / `nsh test --device` 安装开发宿主；Android 13+ `glassEffect` 有对应材质 |

## 4. 验证

本机（macOS arm64，`nsh 0.10.0 (138a434)`，CLI 与 crate 同版本，Rust 1.100.1）：

- `nsh check` 退出码 0，无类型错误；唯一的告警是既有的 `unused dependency nsh-base`（生成的平台入口调用 `nsh_base::registry()`，不能删）
- `nsh test` 退出码 0：Rust 436 项通过；TSX 556 项，548 通过、0 失败、8 跳过（`test-fixtures/Visual.test.tsx` 的明暗主题渲染，需真实渲染后端）
- `nsh build` 退出码 0：664.9 KB js、2.6 MB bytecode、1 asset
- `cargo fmt --all -- --check` 通过
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` 通过（同上唯一 manifest 告警）
- `cargo test --locked --workspace --all-targets --exclude nsh-app-alphaio-byok` 通过：69 项（`cursor-capture` 30、`cursor-protocol-extractor` 39）
- `deslop-please --all-features` 输出 `deslop-please: ok`
- `node .github/scripts/check-release.mjs` 通过；`node --test .github/scripts/*.test.mjs` 32 项通过
- 五平台 `nsh package` 与 macOS `--sign -` 归档由 CI 的 Package 矩阵验证（本机未重跑完整打包）

本机注意：`providers::local_magpie::tests::watcher_updates_in_memory_models_on_atomic_rename_without_persisting_them` 在沙箱里跑会超时（fsevents 被拦），在正常 shell 里 0.8 秒通过；与 0.10 无关，CI 不受影响。

## 5. 未处理

- `docs/NSH_UPGRADE_0_7.md` / `NSH_UPGRADE_0_8.md` / `NSH_UPGRADE_0_9.md` 里的旧版本内容是历史事实，不改写。
- 0.10 的新能力（共享转场、拖放、`linkedSignal`、异步 `computed` / `<Loading>`、WebGPU、界面缩放等）本应用暂无对应界面需求，不迁移。
- 0.10 的设计准则变化随技能同步，不改动现有界面。
