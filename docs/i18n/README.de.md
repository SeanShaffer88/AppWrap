<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · **Deutsch** · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Erstellen Sie eigene Windows-Installer.**

AppWrap vereint Windows Setup (.exe) und PortableApps-Pakete in einem Offline-first-Arbeitsbereich. Die CLI automatisiert Windows-Setup-Builds. Windows 11 x64 ist das verifizierte Ziel.

> Maschinell übersetzte Kurzanleitung, noch nicht geprüft. Dokumentationsübersetzungen bedeuten keine lokalisierte Studio-Oberfläche. Das ausführliche englische Handbuch bleibt maßgeblich.

## Download

Diese Anleitung beschreibt die stabile Version 1.16.4. MSI installiert Studio für das aktuelle Konto; PAF installiert das PortableApps-Paket mit `AppWrapPortable.exe`. Die Beispiel-EXE ist ein inertes generiertes Setup, nicht der Studio-Installer.

[Neueste stabile Version](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [Windows Studio MSI](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Setup.msi)
- [Studio PortableApps](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Portable.paf.exe)
- [Inertes Beispiel-EXE](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Sample-Setup.exe)
- [Notizen und SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.4)

**Sicherheit:** Nur von der offiziellen Veröffentlichung herunterladen und SHA-256 mit den veröffentlichten Werten vergleichen. Eine Hash-Übereinstimmung prüft Integrität, nicht unabhängig die Herausgeberidentität; keine Authenticode-Signatur wird behauptet. Für das Beispiel-Setup den öffentlichen Ed25519-Schlüssel aus den vertrauenswürdigen Release-Notizen außerhalb des Installers prüfen, nicht aus der Datei kopieren. Der Beispielschlüssel gilt nicht für MSI/PAF. Bei nicht überprüfbarer Herkunft oder Datei abbrechen und Windows-Warnungen nicht automatisch umgehen.

Studio benötigt Microsoft Edge WebView2 Runtime; für Offline-PCs den eigenständigen x64 Evergreen-Installer vorher besorgen. CLI und MCP-stdio-Server benötigen WebView2 nicht.

## Erstes Paket

1. Anwendungsordner ablegen/auswählen; lokal erkannte Metadaten prüfen, ohne die Anwendung auszuführen.
2. Windows Installer, PortableApps oder beide wählen und Ausgabeort festlegen.
3. Advanced Options für Manifest, Signatur und Einstellungen öffnen. Windows Setup verlangt einen expliziten lokalen Signaturschlüssel. PortableApps benötigt ein korrekt formatiertes Quellverzeichnis und autorisierte, festgelegte Werkzeuge.
4. Lokal erstellen und vor Weitergabe testen. Ctrl+S speichert; F7 startet den Build-Ablauf. Die Browservorschau kann nicht kompilieren.

## Updates generierter Installer

Diese Regeln gelten für mit dem aktuellen Runtime erzeugte EXE-Dateien, nicht für Studio-MSI/PAF. Automatische Updates ohne wiederholte Fragen gelten nur für strikt neuere, kompatible, signierte Pakete mit geprüfter Installation des aktuellen Benutzers. Erstinstallationen behalten den Assistenten. Mehrdeutige Pfade, Signaturwechsel, systemweite Installation und komplexe Integrationen erfordern Prüfung; Downgrades werden abgelehnt. Geprüfte Verknüpfungs-/Startoptionen bleiben erhalten.

`upgrade_close_window_class` ist eine explizite Option für eine signierte Anwendung mit ordnungsgemäßem Schließvertrag: speichern und beenden oder WM_CLOSE ablehnen. `upgrade_hidden_restart_flag` stellt den versteckten Zustand des Hauptfensters nur bei geprüftem signierten Vertrag wieder her. Setup erzwingt kein Beenden, stellt keinen ungespeicherten Speicher wieder her und übernimmt keine Befehlszeilen. Nur die zuvor laufende geprüfte App wird neu gestartet; geschlossene Apps bleiben geschlossen. Bei verweigerter Schließung wird die Nutzlast nicht verändert. Bei geprüftem Fehler vor dem Schreiben kann die zuvor geprüfte App erneut geöffnet werden.

AppWrap-eigene Hilfsprozesse verbergen Konsolen, nicht absichtlich geöffnete Drittanbieterfenster oder UAC. Vorhandene Pakete behalten ihre eingebettete Runtime bis zum Neuerstellen. Prüfen Sie vor Weitergabe die Grenzen nativer Tests.

## Werkzeuge und Sicherheit

CLI und MCP teilen Studio-Logik. `AppWrap.exe --mcp` nutzt stdio ohne Netzwerkdienst. Erhöhte, PowerShell-, Dienst-, Firewall- und Plugin-Aktionen erfordern ausdrückliche Zustimmung. Inhalte und Hashes werden geprüft, Änderungen protokolliert, unsichere Zustände abgelehnt. Optionale Plugins per SHA-256 festgelegt. Lokale Telemetrie standardmäßig deaktiviert.

[Vollständiges Handbuch (Englisch)](../../README.md) · [Manifest](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Sicherheit](../SECURITY.md) · [Verifikation](../VERIFICATION.md) · [MIT-Lizenz](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
