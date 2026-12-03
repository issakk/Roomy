# Roomy

基于 [Native Shell (nsh)](https://github.com/longbridge/nsh) 的 Windows 原生清理软件。
规则格式参考 [FluentCleaner](https://github.com/builtbybel/FluentCleaner) 与 Winapp2。

## 功能

- **原生 Win32 界面**：Rust + nsh，无 Electron / WebView / JavaScript VM；跟随系统浅色或深色主题。
- **Winapp2 INI 导入**：支持文件规则子集，保留原始条目文本、警告、来源与阻止原因。
- **只读扫描**：按规则展开路径，显示完整路径、规则归属、文件大小和空目录候选；扫描可随时停止。
- **先预览，后清理**：内置规则先扫描再清理；**导入规则默认不选中**，且选中后必须额外勾选风险确认。
- **可解释的安全边界**：见下。无法解释或不允许的条目整条阻止，不会“部分执行”。
- **清理日志**：每次永久删除前写入日志；导出报告默认不覆盖已有文件。

## 安全边界

- 永久删除，**不进入回收站**；不提供“自动清理”或定时清理。
- 仅处理**本次扫描快照**中的文件；扫描后新增、改写、替换、硬链接或变为符号链接/junction 的文件一律跳过。
- 删除通过已打开并校验身份的 Windows 文件句柄完成，不做路径删除；重解析点（符号链接、junction）拒绝。
- 仅允许用户 `AppData` 子目录与 Windows `Temp` 内的**缓存/临时/日志目录**；缓存目录只识别明确名称（`Cache`、`Code Cache`、`GPUCache`、`cache2` 等），伪装成缓存的配置目录不会通过。个人文件夹、磁盘根目录、安装目录、系统目录、Roomy 自身数据与规则文件受保护。
- 凭据与用户资料（Cookies、Login Data、浏览历史、书签、密码库、配置）、文档、脚本和程序文件受保护。
- 只读/系统文件、硬链接、最近 N 天（最少 24 小时）内修改的文件跳过。
- 常见浏览器/应用正在运行时，对应缓存规则整条跳过；清理期间每 32 项重新检查。
- `REMOVESELF` 只移除仍为空、且已预览的缓存子目录。
- 不删除注册表、不执行脚本、不支持 Windows 修复类指令或 Disk Cleanup 系统处理器；`Detect`/`DetectFile` 可用于只读检测。
- 不请求管理员权限；无权限的文件保留并写入日志。

**导入社区规则不等于安全。** 完整 Winapp2 数据库包含大量高风险条目；Roomy 只支持受约束的文件规则子集，并对注册表删除、未知指令、宽泛路径、不能安全解释的排除项整条阻止。请始终检查导入条目的路径与警告。

## 获取 Windows 版本

打开本仓库的 [Actions](https://github.com/issakk/Roomy/actions)，选择成功的 **Windows build**，
下载 **Roomy-windows-x64** artifact，解压后启动 `Roomy.exe`。

面向 Windows 10 1809+ / Windows 11，x64。无需安装 NSH、Node.js 或 .NET。
未签名构建可能触发 SmartScreen；只从本仓库下载并核对 `SHA256SUMS.txt`。

## 使用

1. 在左侧勾选规则；“规则说明”可查看原始 INI、警告和阻止原因。
2. 选择保留期限（1 / 7 / 30 天）并开始扫描。
3. 在“扫描明细”中检查路径，取消勾选要保留的文件或目录。
4. 点击“清理所选”，在系统确认框中选择“永久删除”。
5. 每次清理的日志位于应用数据目录（可在“清理记录”中查看完整位置），默认在 `%LocalAppData%\Roomy` 下。

## 开发约束

**禁止在本地编译、运行、测试或调试本项目。**
每个大阶段完成后提交并 push，由 `.github/workflows/windows.yml` 在 Windows runner 上执行：

1. 固定 Rust 工具链、校验 NSH 推荐的 Cargo 下载。
2. CI 内格式化、解析锁文件、测试与 Clippy。
3. Release 编译和 Windows portable artifact 打包（含 SHA-256）。

NSH 固定到 `f9a92de9e5467e99d3b7655c15e8966232b709c7`（0.8.0），关闭 QuickJS、WebView2、媒体和编辑器等未使用特性。
`windows` 绑定仅启用文件系统、进程枚举与只读注册表检测所需模块。

## 许可证与规则

Roomy 的独立代码采用 MIT，NSH 采用 Apache-2.0。
FluentCleaner 的代码采用 MIT；其携带的 Winapp2 数据单独采用 CC-BY-SA-4.0。
Roomy 不打包完整 Winapp2 数据库；内置规则与示例均为独立编写。
详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
