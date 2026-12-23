<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · **Italiano** · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Crea i tuoi programmi di installazione Windows.**

AppWrap unisce Windows Setup (.exe) e pacchetti PortableApps in un ambiente di lavoro orientato all'uso offline. La CLI automatizza la compilazione di Windows Setup. Windows 11 x64 è l'obiettivo verificato.

> Guida rapida tradotta automaticamente e in attesa di revisione. Le traduzioni della documentazione non implicano un'interfaccia Studio localizzata. Il manuale dettagliato in inglese resta il riferimento.

## Scarica

Questa guida descrive la versione stabile 1.16.4. L'MSI installa Studio per l'utente corrente; il PAF installa il pacchetto PortableApps da cui eseguire `AppWrapPortable.exe`. L'EXE di esempio è un setup generato inerte, non l'installatore di Studio.

[Ultima stabile](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [MSI Windows Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Setup.msi)
- [PortableApps Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Portable.paf.exe)
- [EXE di esempio inerte](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Sample-Setup.exe)
- [Note e SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.4)

**Sicurezza:** scarica dalla pubblicazione ufficiale e confronta lo SHA-256 con i valori nelle note. La corrispondenza verifica l'integrità, non l'identità indipendente del produttore; non si afferma una firma Authenticode. Per il setup di esempio verifica la chiave pubblica Ed25519 nelle note affidabili esterne all'installer, non una chiave copiata dal file stesso. La chiave esempio non si applica a MSI/PAF. Se non puoi verificare fonte o file, fermati e non ignorare automaticamente gli avvisi.

Studio richiede Microsoft Edge WebView2 Runtime; per PC offline procurati prima l'installer Evergreen x64 autonomo. CLI e server MCP stdio non ne hanno bisogno.

## Primo pacchetto

1. Trascina o scegli la cartella dell'applicazione; controlla i metadati rilevati localmente senza eseguirla.
2. Scegli Windows Installer, PortableApps o entrambi e la destinazione.
3. Apri Advanced Options per manifesto, firma e impostazioni. Windows Setup richiede una chiave locale esplicita; PortableApps una cartella sorgente formattata e strumenti fissati/autorizzati.
4. Compila localmente e testa prima di distribuire. Ctrl+S salva; F7 avvia il flusso di compilazione. L'anteprima del browser non compila.

## Aggiornamenti degli installer generati

Queste regole riguardano gli EXE generati con il runtime attuale, non l'MSI/PAF di Studio. Gli aggiornamenti automatici senza domande valgono solo per pacchetti strettamente più recenti, compatibili, firmati e per installazioni verificate dell'utente corrente. Le prime installazioni mantengono la procedura guidata. Percorsi ambigui, cambio firmatario, installazione di sistema e integrazioni complesse richiedono revisione; il downgrade è rifiutato. Le opzioni di collegamenti/avvio verificate restano conservate.

`upgrade_close_window_class` è un'opzione esplicita per un'app firmata con contratto di chiusura normale: deve salvare e terminare o opporsi a WM_CLOSE. `upgrade_hidden_restart_flag` ripristina lo stato nascosto della finestra principale solo con contratto firmato verificato. Setup non forza la chiusura, non ripristina memoria non salvata e non copia righe di comando. Riavvia solo un'app verificata prima in esecuzione; un'app chiusa resta chiusa. Se la chiusura è rifiutata, il contenuto non cambia. Un errore verificato prima della scrittura consente di tentare la riapertura dell'app precedente verificata.

Gli helper AppWrap nascondono le console, non finestre di terze parti aperte deliberatamente né UAC. I pacchetti esistenti mantengono il runtime incorporato finché non vengono rigenerati. Consulta i limiti dei test nativi prima di distribuire.

## Strumenti e sicurezza

CLI e MCP condividono la logica di Studio. `AppWrap.exe --mcp` usa stdio senza servizio di rete. Azioni elevate, PowerShell, servizi, firewall e plugin richiedono approvazione esplicita. Si verificano firme e hash, si registrano modifiche e si rifiutano stati incerti. Plugin opzionali fissati tramite SHA-256. Telemetria locale disattivata per impostazione predefinita.

[Manuale completo (inglese)](../../README.md) · [Manifesto](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Sicurezza](../SECURITY.md) · [Verifica](../VERIFICATION.md) · [Licenza MIT](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
