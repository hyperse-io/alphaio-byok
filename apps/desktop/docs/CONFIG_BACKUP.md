# 移植记录：配置备份

上游实现：`cursor-byok-next` v0.1.7 的 `apps/desktop/src/backend/backup/`、`src/providers/store/backup.rs`、`src/screens/BackupSettings.tsx` 与 `lib.rs` 的 `Backup` 类。
本移植：同一套模块路径，格式名、默认文件名、数据目录与 native 模块改为 AlphaIO BYOK。

范围只有一件事：**把用户可迁移的配置导出成一份 JSON，并在导入前预览、按范围与合并策略恢复**。不导出本地 CA、接管运行态、`daemon.cjs` 钩子与 `daemon-patch/` 备份、CLI 启动脚本、调用记录、规则镜像、字体缓存与系统登录项。

## 目录映射

```text
cursor-byok-next/apps/desktop/src/                 apps/desktop/src/
├── backend/backup/mod.rs                         backend/backup/mod.rs
├── backend/backup/crypto.rs                      backend/backup/crypto.rs
├── backend/backup/tests.rs                       backend/backup/tests.rs
├── providers/store/mod.rs（备份方法）             providers/store/mod.rs
├── backend/catalog/mod.rs（export/replace/rollback） backend/catalog/mod.rs
├── backend/web_tools/config.rs                   backend/web_tools/config.rs
├── backend/image_gen/config.rs                   backend/image_gen/config.rs
├── screens/BackupSettings.tsx                    screens/BackupSettings.tsx
└── lib.rs Backup                                 lib.rs Backup
```

## 不变量

1. **导出只写用户选定路径。** 文件以临时文件加原子重命名落盘，Unix 权限 `0o600`；上限 16 MiB。
2. **检查不改本地。** `inspectBackup` 只读解析；加密文件在密码正确前不返回预览。
3. **导入绑定摘要。** 确认导入必须带上预览阶段的 `contentDigest`，文件被替换后拒绝写入。
4. **仅供应商不碰其他设置。** `providers-only` 只改 `providers.json` 与 Local Magpie 运行时。
5. **脱敏合并不覆盖已有密钥。** 备份不含密钥且模式为合并时，保留本地同 ID 供应商密钥、模型请求头，以及联网工具与图片生成密钥。
6. **失败回滚。** 目录、联网工具或供应商写入失败时，按导入前磁盘字节与内存快照还原；图片生成在上游同样不单独快照，写入本身是原子的。
7. **测试隔离。** 备份测试只用临时目录，不读写真实数据目录。

## 主路径

```text
设置页「网络」
├── 导出 → Backup.pickExportPath → Backup.exportBackup
│           └── providers / catalog / web-tools / image-gen / grok_cli / preferredPort / desktop / UI
├── 导入 → Backup.pickImportPath → Backup.inspectBackup
│           ├── 加密且无密码 → 密码框
│           └── 预览 → Backup.importBackup（expectedDigest）
│                 ├── Rust 写入共享 store
│                 └── TSX 应用 Harness / Desktop / Storage 偏好；部分失败记入警告
```

## 差异清单

| # | 主题 | 上游 v0.1.7 | 本仓库 | 原因 |
|---|---|---|---|---|
| 1 | 格式名 | `cursor-byok-next-backup` | `alphaio-byok-backup` | 应用标识不同，不能互相当成本应用备份 |
| 2 | 默认文件名 | `cursor-byok-next-backup-YYYYMMDD-HHMMSS.json` | `alphaio-byok-backup-YYYYMMDD-HHMMSS.json` | 同上 |
| 3 | native 模块 | `cursor-byok-next/native` | `alphaio-byok/native` | 本应用标识 |
| 4 | Magpie 导入后刷新 | `refresh_local_magpie_runtime` | `apply_imported_local_magpie` 调用已有 `apply_local_magpie_runtime` | 本仓库没有第二个 Magpie 刷新入口 |
| 5 | 供应商存储 | 备份方法写在 `store/mod.rs` | 同样写在 `store/mod.rs` | 本仓库 store 仍是单文件加测试；URL 规范化与 `ModelPrice` 上移到 `providers/mod.rs`，避免单文件超过 2000 行 |
| 6 | catalog 路径 | `backend/catalog/mod.rs` | `backend/catalog/{mod,tests}.rs` | 本仓库原先把 catalog 收成单文件；备份方法并入后单文件会超过 2000 行，按本仓库其它 backend 模块把测试拆到 `tests.rs` |
| 7 | 供应商文件上限 | `mutate` 拒绝超过 16 MiB 的 `providers.json` | 同样拒绝 | 备份测试依赖这条上限；也避免无界系统提示把存储文件写爆 |
| 8 | 偏好持久化 | `chooseLocale` / `chooseAppearance` / `setAutoUpdateCheck` 可等待 | 同样可等待 | 导入后 Storage 失败必须变成部分警告，不能报静默成功 |
```
