<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Italiano](README.it.md) · **Português (Brasil)** · [Polski](README.pl.md) · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Crie seus próprios instaladores Windows.**

AppWrap reúne Windows Setup (.exe) e pacotes PortableApps em um ambiente de trabalho voltado ao uso offline. A CLI automatiza builds de Windows Setup. Windows 11 x64 é o alvo verificado.

> Guia rápido traduzido automaticamente, aguardando revisão. As traduções de documentação não implicam interface Studio localizada. O manual detalhado em inglês é a referência.

## Baixar

Este guia descreve a versão estável 1.16.4. O MSI instala Studio para a conta atual; o PAF instala o pacote PortableApps com `AppWrapPortable.exe`. O EXE de exemplo é um instalador gerado inerte, não o instalador Studio.

[Última estável](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [MSI Windows Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Setup.msi)
- [PortableApps Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Portable.paf.exe)
- [EXE de exemplo inerte](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Sample-Setup.exe)
- [Notas e SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.4)

**Segurança:** baixe da publicação oficial e compare o SHA-256 com os valores publicados. O hash correspondente verifica integridade, não identidade independente do editor; não há afirmação de assinatura Authenticode. Para o EXE de exemplo, verifique sua chave pública Ed25519 nas notas confiáveis fora do instalador, não uma chave copiada do próprio arquivo. A chave exemplo não se aplica a MSI/PAF. Pare se não conseguir verificar fonte ou arquivo e não ignore alertas automaticamente.

Studio precisa do Microsoft Edge WebView2 Runtime; para PC offline, obtenha antes o instalador Evergreen x64 independente. CLI e servidor MCP stdio não precisam do WebView2.

## Primeiro pacote

1. Solte ou escolha a pasta da aplicação e revise metadados detectados localmente, sem executar o aplicativo.
2. Escolha Windows Installer, PortableApps ou ambos e o destino.
3. Abra Advanced Options para manifesto, assinatura e opções. Windows Setup exige uma chave de assinatura local explícita. PortableApps exige pasta fonte formatada e ferramentas fixadas/autorizadas.
4. Compile localmente e teste antes de distribuir. Ctrl+S salva; F7 abre o fluxo de build. A prévia no navegador não compila.

## Atualizações de instaladores gerados

As regras valem para os EXE gerados pelo runtime atual, não para MSI/PAF de Studio. Atualizações automáticas sem perguntas só ocorrem para pacotes estritamente mais novos, compatíveis, assinados e correspondentes a uma instalação verificada da conta atual. Instalações novas conservam o assistente. Caminhos ambíguos, troca de signatário, instalação de máquina e integrações complexas exigem revisão; downgrade é recusado. Opções de atalho/inicialização verificadas são preservadas.

`upgrade_close_window_class` é opção explícita para aplicativo assinado com contrato de fechamento normal: deve salvar e sair ou vetar WM_CLOSE. `upgrade_hidden_restart_flag` restaura o estado oculto da janela principal somente com contrato assinado verificado. Setup não força o fechamento, não restaura memória não salva nem copia argumentos de comando. Reinicia apenas o aplicativo verificado que estava em execução; aplicativo fechado continua fechado. Se o fechamento for recusado, não altera o payload. Uma falha verificada antes de gravação permite tentar reabrir o aplicativo anterior verificado.

Auxiliares do próprio AppWrap ocultam suas janelas de console, não janelas deliberadas de terceiros ou UAC. Pacotes existentes mantêm o runtime incorporado até serem recriados. Consulte limites de verificação nativa antes de distribuir.

## Ferramentas e segurança

CLI e MCP compartilham a lógica do Studio. `AppWrap.exe --mcp` usa stdio sem serviço de rede. Ações elevadas, PowerShell, serviços, firewall e plugins exigem aprovação explícita. O conteúdo e hashes são verificados, alterações registradas e estados incertos recusados. Plugins opcionais fixados por SHA-256. Telemetria local desativada por padrão.

[Manual completo (inglês)](../../README.md) · [Manifesto](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Segurança](../SECURITY.md) · [Verificação](../VERIFICATION.md) · [Licença MIT](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
