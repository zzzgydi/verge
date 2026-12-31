# 代码签名政策（Code signing policy）

**目前发布的 Windows 版本尚未签名。** Windows 可能显示“未知发布者”。文件属性里的产品名和版本号无法证明发布者身份。Verge 尚未取得 SignPath Foundation 的签名资格或证书。

## 如何检查下载文件

请从 [GitHub Releases](https://github.com/zzzgydi/verge/releases) 或 [官网](https://useverge.app/) 下载。将下载文件的 SHA-256 与同一版本、同一架构的校验值比对。例如，在 PowerShell 中运行 `Get-FileHash .\Verge-windows-arm64.zip -Algorithm SHA256`。若结果不同，请停止安装。摘要能帮助发现文件变化，单凭摘要无法确认发布者身份。

对于已签名的 Windows 可执行文件，可在 **属性 → 数字签名** 中查看签名者和验证结果。每个构建的签名状态以发布说明为准。应用内更新清单的签名、macOS Developer ID 和 Windows Authenticode 分别验证不同对象。

## 谁负责审核和批准

当前由维护者 [zzzgydi](https://github.com/zzzgydi) 负责提交代码、审核外部贡献及批准发布。以上职责由同一人承担。外部贡献须经过审核。启用签名后，仓库和签名服务的访问均须使用多因素认证，构建须可追溯至已审核的发布标签，每次签名请求均须人工批准。

## 签名范围

Windows 计划签署 Verge 桌面主程序、特权 Helper 和 Setup 安装器。便携 ZIP 包含可执行文件。[Mihomo](https://github.com/MetaCubeX/mihomo) 和 [Verge Tap](https://github.com/zzzgydi/verge-tap) 来自独立发布的版本，打包时核对固定摘要。安装器签名不代表其中每个组件均已单独签名。

启用签名前，我们会在本页和发布说明中公开签名者名称、签名范围和核验方法。

请阅读[桌面客户端隐私政策](https://useverge.app/desktop-privacy/)。发现签名异常或文件摘要不一致时，请通过[私密安全报告](https://github.com/zzzgydi/verge/security/advisories/new)联系维护者。
