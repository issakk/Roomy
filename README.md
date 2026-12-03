# Roomy

基于 [Native Shell (nsh)](https://github.com/longbridge/nsh) 的 Windows 原生清理软件。
规则格式参考 [FluentCleaner](https://github.com/builtbybel/FluentCleaner) 与 Winapp2。

## 当前阶段

已建立 Rust / Win32 原生窗口、浅色与深色主题，以及 GitHub Actions 构建链路。
当前骨架版本**不会扫描或删除文件**。下一阶段接入规则导入、扫描、预览与确认清理。

## 获取 Windows 版本

打开本仓库的 [Actions](https://github.com/issakk/Roomy/actions)，选择成功的 **Windows build**，
下载 **Roomy-windows-x64** artifact，解压后启动 `Roomy.exe`。
面向 Windows 10 1809+ / Windows 11，x64 架构。无需安装 NSH、Node.js 或 .NET。
未签名的早期构建可能触发 Windows SmartScreen；只从本仓库下载并核对 `SHA256SUMS.txt`。

## 安全边界

- 先扫描和查看路径，再由用户明确确认删除；不自动清理或请求管理员权限。
- 导入的 Winapp2 规则始终默认不选中，不信任其 `Default=True`。
- 不执行注册表删除、脚本、Windows 修复或 Disk Cleanup 系统处理器。
- 危险路径、不认识的清理指令、无法解释的排除规则将阻止对应规则清理。
- 社区规则不等于安全规则；导入支持是经过约束的文件规则子集，不承诺全量兼容。

## 开发约束

**禁止在本地编译、运行、测试或调试本项目。**
每个大阶段完成后提交并 push，由 `.github/workflows/windows.yml` 在 Windows runner 上执行：

1. 固定 Rust 工具链、校验 NSH 推荐的 Cargo 下载。
2. 格式检查、测试和 Clippy。
3. Release 编译和 Windows portable artifact 打包。

`Cargo.lock` 首次由 Actions 生成，作为 artifact 保存后纳入仓库；不在本地运行 Cargo 生成它。
NSH 固定到 `f9a92de9e5467e99d3b7655c15e8966232b709c7`，关闭 QuickJS、WebView2、媒体和编辑器等未使用特性。

## 许可证与规则

Roomy 的独立代码采用 MIT，NSH 采用 Apache-2.0。
FluentCleaner 的代码采用 MIT；其携带的 Winapp2 数据单独采用 CC-BY-SA-4.0。
Roomy 不打包完整 Winapp2 数据库；用户可自行下载并导入。
详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
