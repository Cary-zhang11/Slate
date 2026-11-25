# Device Console — Windows 签名与发布核对

最后核对：2026-11-25

## 当前状态

| 项 | 状态 | 说明 |
|---|---|---|
| 代码签名（Authenticode） | ❌ 未配置 | `tauri.conf.json` 的 `bundle.windows` 未设 `certificateThumbprint` / `signCommand` / `timestampUrl` |
| MSI 生命周期 | ✅ 已实测 | 见 `evidence/manifests/installer-msi-lifecycle-2026-11-25.json` |
| SBOM | ✅ 已生成 | `docs/compliance/sbom.cdx.json`（`node tools/release/generate-sbom.mjs`） |
| 隐私/数据说明 | ✅ 已补 | `docs/compliance/privacy.md` |
| 顶层 LICENSE / NOTICE | ⚠️ 待定 | 许可证选择需项目所有者决定（见隐私文档待办） |

**当前 MSI 未签名**，Windows SmartScreen / 企业策略可能拦截或告警。
签名需要一张**真实的代码签名证书**（OV/EV 或企业内部 CA），这是
外部资源，无法在本仓库内"开发"出来——这里标记为 **NEEDS REAL CERT**。

## 接入真实证书（取得证书后）

在 `apps/desktop/src-tauri/tauri.conf.json` 的 `bundle.windows` 下加入：

```jsonc
"windows": {
  // 方式一：本机证书存储中的指纹（signtool 自动选取）
  "certificateThumbprint": "<40-hex SHA1 thumbprint>",
  "digestAlgorithm": "sha256",
  "timestampUrl": "http://timestamp.digicert.com"
}
```

或使用自定义签名命令（CI / HSM / 云签名）：

```jsonc
"windows": {
  "signCommand": {
    "cmd": "smctl",                  // 或 signtool / AzureSignTool 等
    "args": ["sign", "--input", "%1"]
  }
}
```

要点：

- MSI 与内置 `device-console-app.exe` 都应签名；Tauri 打包时对 MSI 用
  `signtool`，`signCommand` 会同时作用于可执行文件。
- 升级测试已验证 `UpgradeCode` 主升级路径（见安装实测证据）；签名**不**改变
  `ProductCode`/`UpgradeCode`，但应保证同一发布者的多版本用同一证书签名，
  避免 SmartScreen 声誉重置。
- 证书私钥**不得**入库；CI 用机密存储/HSM。

## 验收口径（取得证书后需复测）

1. `Get-AuthenticodeSignature <msi>` 返回 `Valid`，链到受信根。
2. 未提权的标准用户可完成安装（当前包为 per-machine `ALLUSERS=1`，需提权；
   若要求标准用户免提权安装，须改 `installMode=perUser` 并重打包后重测
   安装/卸载/升级矩阵）。
3. WebView2 运行时缺失/离线的恢复路径（另一验收项，未在本轮覆盖）。
