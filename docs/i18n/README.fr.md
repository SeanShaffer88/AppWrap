<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · **Français** · [Deutsch](README.de.md) · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Créez vos propres installateurs Windows.**

AppWrap regroupe la création de Windows Setup (.exe) et de paquets PortableApps dans un espace de travail conçu pour fonctionner hors connexion. La CLI automatise la compilation de Windows Setup. Windows 11 x64 est la cible vérifiée.

> Guide rapide traduit automatiquement, en attente de révision. Les traductions de la documentation n'impliquent pas une interface Studio localisée. Le manuel détaillé en anglais reste la référence.

## Télécharger

Ce guide décrit la version stable 1.17.0. Le MSI installe Studio pour l'utilisateur courant ; le PAF installe le paquet PortableApps avec `AppWrapPortable.exe`. L'EXE exemple est un installateur généré inerte, pas l'installateur Studio.

[Dernière stable](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [MSI Studio Windows](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Setup.msi)
- [PortableApps Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Portable.paf.exe)
- [EXE exemple inerte](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Sample-Setup.exe)
- [Notes et SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0)

**Sécurité :** téléchargez depuis la publication officielle et comparez SHA-256 avec les valeurs publiées. Un hash identique vérifie l'intégrité, pas l'identité indépendante de l'éditeur ; aucune signature Authenticode n'est affirmée. Pour l'EXE exemple, vérifiez sa clé publique Ed25519 à partir des notes de publication fiables, hors du fichier ; ne faites pas confiance à une clé copiée depuis l'installateur. La clé exemple ne s'applique pas au MSI/PAF. Arrêtez-vous si le fichier ou la source ne peut être vérifié, sans contourner automatiquement les avertissements.

Studio nécessite Microsoft Edge WebView2 Runtime ; sur un PC hors ligne, obtenez d'abord l'installateur Evergreen x64 autonome. La CLI et le serveur MCP stdio n'en ont pas besoin.

## Premier paquet

1. Déposez/sélectionnez le dossier de l'application, puis contrôlez les métadonnées détectées localement sans exécuter l'application.
2. Choisissez Windows Installer, PortableApps ou les deux, puis la destination.
3. Ouvrez Advanced Options pour le manifeste, la signature et les options. Windows Setup exige une clé de signature locale explicite. PortableApps requiert un dossier source au format approprié et des outils épinglés/autorisés.
4. Compilez localement et testez avant distribution. Ctrl+S enregistre ; F7 ouvre le processus de compilation. L'aperçu navigateur ne compile pas.

## Mises à jour des installateurs générés

Les règles concernent les EXE générés avec le runtime actuel, pas le MSI/PAF de Studio. Les mises à jour automatiques sans questions ne s'appliquent qu'aux paquets strictement plus récents, compatibles, signés et correspondant à une installation vérifiée pour l'utilisateur courant. Les premières installations gardent l'assistant. Chemins ambigus, changement de signataire, installation système et intégrations complexes nécessitent un examen ; les retours en arrière sont refusés. Les choix de raccourci/démarrage vérifiés restent conservés.

`upgrade_close_window_class` est une option explicite pour une application signée avec contrat de fermeture normale : elle doit enregistrer et quitter ou opposer son veto à WM_CLOSE. `upgrade_hidden_restart_flag` permet de restaurer l'état masqué de la fenêtre principale seulement si le contrat signé est vérifié. Setup ne force pas l'arrêt, ne restaure pas la mémoire non enregistrée et ne copie pas les lignes de commande. Seule une application vérifiée auparavant active redémarre ; une application fermée reste fermée. En cas de refus de fermeture, aucune modification du contenu. Un échec vérifié avant écriture permet de tenter de rouvrir l'ancienne application vérifiée.

Les auxiliaires AppWrap masquent leur console, pas les fenêtres ouvertes volontairement par des tiers ni UAC. Les paquets existants gardent leur runtime incorporé jusqu'à régénération. Consultez les limites de qualification native avant distribution.

## Outils et sécurité

CLI et MCP partagent la logique de Studio. `AppWrap.exe --mcp` utilise stdio sans service réseau. Les actions élevées, PowerShell, services, pare-feu et plugins nécessitent une approbation explicite. Le contenu est authentifié et les hashes vérifiés ; les changements sont journalisés, les états incertains refusés. Les plugins facultatifs sont épinglés par SHA-256. La télémétrie locale est désactivée par défaut.

[Manuel complet (anglais)](../../README.md) · [Manifeste](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Sécurité](../SECURITY.md) · [Vérification](../VERIFICATION.md) · [Licence MIT](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
