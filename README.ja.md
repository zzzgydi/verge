<div align="center">

<a href="https://useverge.app/en/">
  <img src="site/public/app-icon.png" width="112" height="112" alt="Verge 公式サイト">
</a>

# Verge

**プロキシの管理、ルートのテスト、HTTP トラフィックの検査を、1 つのネイティブデスクトップアプリで。**

Rust、GPUI、Mihomo で構築され、ライト/ダークテーマと、英語・簡体字中国語の表示に対応しています。

[公式サイト](https://useverge.app/en/) · [ドキュメント](https://useverge.app/en/docs/) · [リリース](https://github.com/zzzgydi/verge/releases) · [セキュリティ](SECURITY.md) · [English](README.md) · [简体中文](README.zh-CN.md)

[![Platform](https://img.shields.io/badge/macOS-15%2B%20Apple%20Silicon-black?logo=apple)](https://github.com/zzzgydi/verge/releases)
[![Cross-Platform](https://img.shields.io/badge/Linux%20%7C%20Windows-x64%20%7C%20ARM64-4b5563)](https://github.com/zzzgydi/verge/releases)
[![Core](https://img.shields.io/badge/Mihomo-1.19.36-6366f1)](assets/mihomo/manifest.json)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/overview-dark.webp">
  <img src="site/public/overview-light.webp" width="960" alt="サンプルのネットワークトラフィック、ノードの遅延、アクティブな接続、プロキシグループを表示した Verge のダッシュボード">
</picture>

</div>

---

## 機能

- **ネイティブな Rust & GPUI** — ウィンドウとデーモンは別々に動作します。macOS では、ウィンドウを閉じてもメニューバーからプロキシを管理できます。
- **プロファイルとノードプール** — ローカルの YAML ファイルやリモートのサブスクリプションをインポートできます。また、プール内のノードを使って、プロキシグループ、チェーン、ルーティングルールを構成することもできます。
- **パイプラインとスクリプト** — YAML のオーバーライド、ルール、サンドボックス化された JavaScript を順番に適用します。グローバルとプロファイルごとのパイプラインは個別にオン/オフを切り替えられ、サブスクリプションを更新しても維持されます。
- **システムプロキシと TUN** — システムプロキシ、PAC、バイパスルールを管理します。TUN モードでは特権ヘルパーを使用し、そのインストールには別途承認が必要です。
- **リアルタイムの可視化とネットワークテスト** — リアルタイムのトラフィック、プロキシの遅延、ルール、接続、ログを追跡できます。専用のテストページでは、直接接続とプロキシ経由の IPv4/IPv6 の比較チェック、サイトへの疎通確認、Route Probe を利用できます。
- **MitM キャプチャと書き換え** — 同梱のキャプチャエンジン [`verge-tapd`](https://github.com/zzzgydi/verge-tap) を使用して、HTTP/HTTPS、SSE、WebSocket のトラフィックをリアルタイムに検査し、Whistle 形式の書き換え/ブレークポイントルールを記述し、QR コードで LAN 内のデバイスに CA 証明書をインストールできます。
- **Tailscale と自動化** — Mihomo を通じて Tailscale ネットワークに直接接続できます(MagicDNS、サブネットルーティング、出口ノード、TailRemote)。あわせて、ローカルのネットワーク診断、スマートフェイルオーバー、Wi-Fi シーンも利用できます。
- **ローカル MCP サーバー** — 許可した AI クライアントから、プロキシ、プロファイル、キャプチャしたトラフィックを調べられるようにします。サーバーはデフォルトで無効です。有効にするとループバックで待ち受け、OAuth 2.1 と Bearer トークンに対応します。書き込みアクセスには別途承認が必要です。

---

## インストール

現在、Windows 版は Authenticode 署名なしで配布されています。インストールする前に、[コード署名ポリシー](docs/code-signing.md)と[デスクトップ版のプライバシーポリシー](docs/desktop-privacy.md)をお読みください。

### macOS 15 以降

[GitHub Releases](https://github.com/zzzgydi/verge/releases) で、Apple Silicon の場合は `Verge-macos-arm64.dmg`、Intel の場合は `Verge-macos-x86_64.dmg` を選択します。v0.2.1-beta.3 までのリリースでは、Apple Silicon 版のみを提供しています。**Verge.app** を `/Applications` にドラッグして起動してください。

> Verge を自分でビルドする場合は、[ソースからのビルド](https://useverge.app/en/docs/build/)(`make release`)を参照してください。

<details>
<summary><strong>macOS の Gatekeeper に関する注意(未公証のビルド/ローカルビルドの場合)</strong></summary>

macOS が開発元を検証できない場合は、DMG がこのリポジトリから入手したものであることを確認し、SHA-256 チェックサムを検証してください。信頼できるファイルであれば、[特定のアプリを開くための Apple の手順](https://support.apple.com/en-us/102445)に従ってください。破損またはマルウェアであると macOS が報告した場合は、アプリを開かないでください。

</details>

### Windows と Linux

[GitHub Releases](https://github.com/zzzgydi/verge/releases) で、Intel または AMD の PC の場合は `x86_64`、ARM64 デバイスの場合は `arm64` を選択します。

- **Windows** — アーキテクチャに合った `-setup.exe` を実行してユーザー単位でインストールするか、ZIP を展開して `verge-gpui.exe` を起動します。
- **Linux** — `.tar.gz` を展開し、`./verge-gpui` を実行します。公式の 0.2.x アーカイブは Ubuntu 24.04(glibc 2.39)を対象としています。リリースページでは、各ディストリビューション向けのパッケージや AppImage も提供されている場合があります。

ポータブル版のアーカイブを使用する場合は、ディレクトリ全体をまとめて保管してください。詳細は[デスクトップ版のパッケージング](packaging/README.md)を参照してください。

---

## ドキュメント

| ガイド | 内容 |
| --- | --- |
| [ユーザーガイド](https://useverge.app/en/docs/) | プロファイルのインポート、プロキシの選択、ルーティングルールの確認、接続のトラブルシューティング |
| [アーキテクチャとランタイム](docs/architecture.md) | デュアルプロセスモデル、6 段階の設定パイプライン、TUN ヘルパー、オプションの MitM エンジン、Tailscale の詳細、ショートカットとデータパス |
| [開発とビルド](docs/development.md) | 前提条件、`make dev`、環境変数による上書き、リリースのパッケージング、署名と自己更新の検証、テスト |
| [ローカル CLI と MCP サーバー](docs/cli-and-mcp.md) | CLI コマンド、MCP のツールと権限、OAuth 2.1 と Bearer トークンの設定 |
| [プロファイルスクリプト](docs/profile-scripts.md) | サンドボックス化された Boa による JavaScript 変換、例、実行時の制限 |
| [インテリジェント最適化](docs/intelligent-optimization.md) | ネットワーク診断(Doctor)、確認付きのフェイルオーバー、Wi-Fi シーン |
| [デザインと UI](DESIGN.md) | ビジュアル仕様([GPUI Kit](docs/gpui-kit.md) · [UI ガイドライン](docs/ui-guidelines.md)) |
| [Agent Skill](skills/verge-mcp/SKILL.md) | MCP 対応のコーディングアシスタントですぐに使える操作用スキル |

---

## セキュリティ、謝辞、ライセンス

- **セキュリティポリシー**: [SECURITY.md](SECURITY.md)
- **サードパーティに関する通知**: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **ライセンス**: [GPL-3.0-or-later](LICENSE)
