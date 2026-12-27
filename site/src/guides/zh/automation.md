---
title: CLI 与本地 MCP
description: 在终端里查一条分流规则，或者让 AI 助手帮你排查连接问题。两种方式都需要先启动 Verge。
---

## 在终端查一条规则

用 CLI 可以先在本地预估一个域名会走哪个代理组。下面以安装在「应用程序」里的 macOS 版本为例。

```bash
VERGE="/Applications/Verge.app/Contents/MacOS/verge-gpui"
"$VERGE" cli status
"$VERGE" cli explain-rule https://example.com
```

把示例网址换成要检查的网站。`status` 显示当前配置和模式。`explain-rule` 只做本地静态匹配，会跳过 `RULE-SET`、`GEOSITE`、`GEOIP` 以及依赖进程或端口的规则。

要确认实际命中的规则，先访问网站，再打开 **连接** 页，或用下面的命令按域名筛选已建立的连接。

```bash
"$VERGE" cli connections --host example.com --limit 20
```

Linux 便携版在解压目录用 `./verge-gpui` 代替 `"$VERGE"`，Windows PowerShell 用 `.\verge-gpui.exe`。如果要交给脚本处理，在命令末尾加 `--json`。

## 让 AI 助手只读排查

MCP 默认关闭，只在本机监听。如果只用终端，不需要打开它。

1. 在 **设置 → MCP** 启用本地服务，保留 **只读诊断**。
2. 把页面显示的服务地址填进支持 OAuth 的 AI 客户端，默认地址为 `http://127.0.0.1:31415/mcp`。也可以从「快捷接入」选择对应客户端。
3. 回到 Verge，核对请求的客户端和权限，只批准你发起的连接。

可以先问一句「请查一下 example.com 命中了哪条分流规则，只解释结果，不修改配置。」如果没有记录，先用浏览器访问一次目标网站。

## 收回访问权限

在 **设置 → MCP** 查看调用记录，或从 **已授权客户端** 吊销某个客户端的授权。不再使用时可以直接关闭服务。

只有需要助手修改配置时才考虑 **读写控制**。即使使用只读权限，查询结果也可能被 AI 客户端发送给它使用的模型。不要把密钥写在脚本、改写规则或配置注释里。
