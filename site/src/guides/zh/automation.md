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

Linux 便携版在解压目录用 `./verge-gpui` 代替 `"$VERGE"`，Windows PowerShell 用 `.\verge-gpui.exe`。Linux 用户安装版也可直接执行 `~/.local/bin/verge cli status`。需要机器可读的结果时，在命令末尾加 `--json`。

## 让 AI 助手只读排查

MCP 默认关闭，只在本机监听。如果只用终端，不需要打开它。

1. 在 **设置 → MCP** 启用本地服务，保留 **只读诊断**。
2. 把页面显示的服务地址填进支持 OAuth 的 AI 客户端，默认地址为 `http://127.0.0.1:31415/mcp`。也可以从「快捷接入」选择对应客户端。
3. 回到 Verge，核对请求的客户端和权限，只批准你发起的连接。

可以先问一句「请查一下 example.com 命中了哪条分流规则，只解释结果，不修改配置。」如果没有记录，先用浏览器访问一次目标网站。

## 先预览，再决定是否修改

只读模式下可以先让助手检查配置，预览改动。

- 用 `verge_nodes_list` 查询节点来源和已有的出口指标，用 `verge_get_composition` 查看[组装配置](/docs/profiles/)中缺失的节点。
- 用 `verge_pipeline_get` 查看全局或单配置的处理步骤和告警。改规则前，用 `verge_pipeline_preview` 预览结果和校验错误。
- 用 `verge_rulesets_list` 查看规则集被哪些配置引用。新增一条固定分流规则时，让助手先调用 `verge_add_rule` 并传入 `dry_run: true`。这个工具只针对当前配置。

真正修改配置需要在 Verge 选择 **读写控制**，并给客户端授予 `verge:write` 权限。遇到可能中断连接或删除数据的操作，请让助手说明影响，等你确认后再继续。重新生成组装配置等操作无法通过 MCP 撤销。

支持 OAuth 的客户端无需静态令牌。若必须使用 **静态访问令牌**，请妥善保管复制出的配置。令牌泄露后应立即轮换。

## 收回访问权限

在 **设置 → MCP** 查看调用记录，或从 **已授权客户端** 吊销某个客户端的授权。不再使用时可以直接关闭服务。

即使使用只读权限，查询结果也可能被 AI 客户端发送给它使用的模型。不要把密钥写在脚本、改写规则或配置注释里。
