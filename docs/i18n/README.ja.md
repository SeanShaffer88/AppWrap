<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · **日本語** · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**独自の Windows インストーラーを作成。**

AppWrap は Windows Setup（.exe）と PortableApps パッケージをオフライン重視の一つの作業環境で作成できます。CLI で Windows Setup のビルドを自動化できます。検証対象は Windows 11 x64 です。

> 機械翻訳によるクイックガイドで、レビュー待ちです。文書の翻訳は Studio UI のローカライズを意味しません。詳細な英語マニュアルが正式な参照先です。

## ダウンロード

このガイドは安定版 1.17.0 を対象とします。MSI は現在のユーザー向けに Studio をインストールします。PAF は PortableApps パッケージを展開し、`AppWrapPortable.exe` を実行します。サンプル EXE は生成された無害な例であり、Studio インストーラーではありません。

[最新安定版](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [Windows Studio MSI](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Setup.msi)
- [Studio PortableApps](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Portable.paf.exe)
- [無害なサンプル EXE](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Sample-Setup.exe)
- [リリースノートと SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0)

**安全性：** 公式リリースからダウンロードし、公開ノートの SHA-256 値と比較してください。ハッシュの一致は整合性を確認するもので、発行者を独立して認証するものではありません。Authenticode 署名があるという主張ではありません。サンプル Setup の公開 Ed25519 キーは、ファイル自体からではなく、外部の信頼できるリリースノートから確認します。サンプルのキーは MSI/PAF には適用されません。配布元やファイルを確認できない場合は中止し、警告を自動的に回避しないでください。

Studio は Microsoft Edge WebView2 Runtime が必要です。オフライン PC では x64 Evergreen スタンドアロンインストーラーを事前に入手してください。CLI と MCP stdio サーバーには不要です。

## 最初のパッケージ

1. アプリのフォルダーをドロップまたは選択し、実行せずにローカルで検出したメタデータを確認します。
2. Windows Installer、PortableApps または両方と出力先を選択します。
3. Advanced Options でマニフェスト、署名、設定を確認します。Windows Setup には明示的なローカル署名キー、PortableApps には適切にフォーマットされたソースフォルダーと承認済みの固定バージョンツールが必要です。
4. ローカルでビルドし、配布前にテストします。Ctrl+S は保存、F7 はビルドを開始します。ブラウザーのプレビューはコンパイルできません。

## 生成されたインストーラーの更新

この動作は現行ランタイムで生成した EXE に適用され、Studio の MSI/PAF には適用されません。質問を繰り返さない自動更新は厳密に新しい、互換性のある署名付きパッケージで、現在のユーザーの確認済みインストールに対応する場合に限ります。初回インストールではウィザードが表示されます。曖昧なパス、署名者変更、マシン単位、複雑な連携は確認が必要で、ダウングレードは拒否されます。確認済みショートカット・ログイン設定は保持されます。

`upgrade_close_window_class` は正常終了契約を持つ署名済みアプリ向けの明示的なオプションです。アプリは保存して終了するか WM_CLOSE を拒否します。`upgrade_hidden_restart_flag` は署名済み契約を確認できた場合のみメインウィンドウの非表示状態を復元できます。Setup は強制終了や未保存メモリの復元、コマンドラインのコピーを行いません。以前起動中の確認済みアプリだけ再起動し、終了していたアプリは起動しません。終了拒否時はペイロードを書き換えません。確認済みの書き込み前エラーでは以前の確認済みアプリの再起動を試みる場合があります。

AppWrap 自身の補助プロセスはコンソールを隠しますが、第三者が意図的に開くウィンドウや UAC は対象外です。既存パッケージは再生成するまで組み込みランタイムを保持します。配布前にネイティブ検証の限界を確認してください。

## ツールと安全性

CLI と MCP は Studio のロジックを共有します。`AppWrap.exe --mcp` は stdio を使用し、ネットワークサービスはありません。昇格、PowerShell、サービス、ファイアウォール、プラグイン操作には明示的な承認が必要です。内容とハッシュを確認し、変更を記録し、不確実な状態を拒否します。任意のプラグインは SHA-256 で固定します。ローカルテレメトリーは既定でオフです。

[完全マニュアル（英語）](../../README.md) · [マニフェスト](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [セキュリティ](../SECURITY.md) · [検証状況](../VERIFICATION.md) · [MIT ライセンス](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
