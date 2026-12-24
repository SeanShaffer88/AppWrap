<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · [日本語](README.ja.md) · **简体中文**

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**创建自己的 Windows 安装程序。**

AppWrap 在一个离线优先的工作区中创建 Windows Setup（.exe）与 PortableApps 软件包。CLI 可自动化 Windows Setup 构建。已验证的目标为 Windows 11 x64。

> 本快速指南为机器翻译，尚待审校。文档翻译并不意味着 Studio 界面已本地化。详细英语手册是正式参考。

## 下载

本指南介绍稳定版 1.17.0。MSI 为当前用户安装 Studio；PAF 安装 PortableApps 软件包后运行 `AppWrapPortable.exe`。示例 EXE 是惰性的生成安装程序示例，并非 Studio 安装程序。

[最新稳定版](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [Windows Studio MSI](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Setup.msi)
- [Studio PortableApps](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Portable.paf.exe)
- [惰性示例 EXE](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Sample-Setup.exe)
- [发布说明和 SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0)

**安全：** 仅从官方发布页面下载，并与发布说明中的 SHA-256 比较。哈希一致性验证文件完整性，并非独立认证发布者身份；不声明 Windows Authenticode 签名。对于示例 Setup，请从安装文件之外可信的发布说明核实 Ed25519 公钥，不要使用从待检查文件复制的公钥。示例公钥不适用于 MSI/PAF。无法确认来源或文件时请停止，不要自动绕过警告。

Studio 需要 Microsoft Edge WebView2 Runtime；对于离线电脑，可提前获取 x64 Evergreen 独立安装程序。CLI 与 MCP stdio 服务器不需要 WebView2。

## 首个软件包

1. 拖入或选择应用文件夹，检查本地检测的元数据，无需运行该应用。
2. 选择 Windows Installer、PortableApps 或两者，以及输出位置。
3. 打开 Advanced Options 检查清单、签名和设置。Windows Setup 需要明确的本地签名密钥；PortableApps 需要格式正确的源目录及已授权、固定版本的工具。
4. 在本地构建并在分发前测试。Ctrl+S 保存；F7 启动构建流程。浏览器预览不能编译。

## 生成安装程序的升级

这些规则适用于当前运行时生成的 EXE，而非 Studio 的 MSI/PAF。免重复询问的自动升级仅适用于版本严格更新、兼容、已签名且与当前用户确认所有权的安装匹配的软件包。首次安装保留向导。路径不明确、签名者变化、计算机范围和复杂集成需审查；拒绝降级。已验证的快捷方式和登录选项将保留。

`upgrade_close_window_class` 是具有正常退出约定的签名应用的明确选项；应用须保存并退出，或否决 WM_CLOSE。`upgrade_hidden_restart_flag` 仅在签名约定验证后恢复主窗口隐藏状态。Setup 不强制结束进程、不恢复未保存的内存，也不复制命令行参数。仅重新打开之前运行的已验证应用；之前关闭则保持关闭。拒绝关闭时不修改负载。经验证的写入前失败可尝试重新打开先前已验证的应用。

AppWrap 自身辅助程序隐藏控制台，不包含第三方主动打开的窗口或 UAC。既有包保留内嵌运行时，直到重新生成。分发前请查阅原生验证范围与限制。

## 工具和安全

CLI 与 MCP 共享 Studio 逻辑。`AppWrap.exe --mcp` 使用 stdio，无网络服务。提升权限、PowerShell、服务、防火墙和插件操作须明确批准。验证内容及哈希，记录更改，拒绝不安全或不确定状态。可选插件通过 SHA-256 固定。本地遥测默认关闭。

[完整手册（英语）](../../README.md) · [清单](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [安全](../SECURITY.md) · [验证状态](../VERIFICATION.md) · [MIT 许可证](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
