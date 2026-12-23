<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · **Polski** · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Twórz własne instalatory Windows.**

AppWrap łączy Windows Setup (.exe) i pakiety PortableApps w środowisku przeznaczonym do pracy offline. CLI automatyzuje kompilację Windows Setup. Zweryfikowanym systemem jest Windows 11 x64.

> Skrócony przewodnik przetłumaczony maszynowo, oczekuje na weryfikację. Tłumaczenia dokumentacji nie oznaczają zlokalizowanego interfejsu Studio. Pełna instrukcja pozostaje po angielsku.

## Pobieranie

Ten przewodnik opisuje stabilną wersję 1.16.4. MSI instaluje Studio dla bieżącego konta; PAF instaluje pakiet PortableApps z `AppWrapPortable.exe`. Przykładowy EXE to nieaktywny wygenerowany instalator, a nie instalator Studio.

[Najnowsze stabilne](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [Windows Studio MSI](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Setup.msi)
- [Studio PortableApps](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Portable.paf.exe)
- [Nieaktywny przykładowy EXE](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.16.4/AppWrap-v1.16.4-x64-Sample-Setup.exe)
- [Informacje i SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.4)

**Bezpieczeństwo:** pobieraj z oficjalnego wydania i porównaj SHA-256 z opublikowanymi wartościami. Zgodność potwierdza integralność, a nie niezależnie tożsamość wydawcy; nie deklaruje się podpisu Authenticode. Dla przykładowego Setup sprawdź publiczny klucz Ed25519 z zaufanych informacji o wydaniu poza instalatorem, nie z samego pliku. Klucz przykładowy nie dotyczy MSI/PAF. Jeśli nie można zweryfikować źródła lub pliku, przerwij i nie omijaj automatycznie ostrzeżeń.

Studio wymaga Microsoft Edge WebView2 Runtime; dla komputera offline pobierz wcześniej samodzielny instalator Evergreen x64. CLI i serwer MCP stdio tego nie wymagają.

## Pierwszy pakiet

1. Upuść lub wybierz folder aplikacji; sprawdź metadane wykryte lokalnie bez jej uruchamiania.
2. Wybierz Windows Installer, PortableApps lub oba oraz miejsce docelowe.
3. Otwórz Advanced Options dla manifestu, podpisu i ustawień. Windows Setup wymaga jawnego lokalnego klucza podpisu. PortableApps wymaga poprawnie sformatowanego folderu źródłowego i przypiętych, autoryzowanych narzędzi.
4. Kompiluj lokalnie i testuj przed dystrybucją. Ctrl+S zapisuje; F7 uruchamia przepływ kompilacji. Podgląd w przeglądarce nie kompiluje.

## Aktualizacje wygenerowanych instalatorów

Reguły dotyczą EXE wygenerowanych aktualnym runtime, nie MSI/PAF Studio. Automatyczne aktualizacje bez pytań dotyczą wyłącznie ściśle nowszych, zgodnych, podpisanych pakietów odpowiadających zweryfikowanej instalacji bieżącego użytkownika. Pierwsza instalacja zachowuje kreator. Niejednoznaczne ścieżki, zmiana podpisującego, instalacja systemowa i złożone integracje wymagają sprawdzenia; downgrade jest odrzucany. Zweryfikowane opcje skrótów i startu są zachowane.

`upgrade_close_window_class` to jawna opcja dla podpisanej aplikacji z kontraktem poprawnego zamknięcia: ma zapisać i zakończyć działanie lub zawetować WM_CLOSE. `upgrade_hidden_restart_flag` przywraca ukryty stan głównego okna tylko po weryfikacji podpisanego kontraktu. Setup nie wymusza zamknięcia, nie przywraca niezapisanej pamięci ani nie kopiuje wierszy poleceń. Ponownie uruchamia tylko wcześniej działającą zweryfikowaną aplikację; zamknięta pozostaje zamknięta. Po odmowie zamknięcia zawartość nie zostaje zmieniona. Zweryfikowana awaria przed zapisem pozwala próbować ponownie otworzyć poprzednią aplikację.

Własne procesy pomocnicze AppWrap ukrywają konsolę, nie zaś celowo otwierane okna innych programów ani UAC. Istniejące pakiety zachowują dołączony runtime do czasu ponownego wygenerowania. Przed dystrybucją sprawdź ograniczenia natywnej kwalifikacji.

## Narzędzia i bezpieczeństwo

CLI i MCP współdzielą logikę Studio. `AppWrap.exe --mcp` korzysta ze stdio bez usługi sieciowej. Działania podwyższone, PowerShell, usługi, zapora i wtyczki wymagają jawnej zgody. Weryfikowana jest zawartość i sumy kontrolne, zmiany zapisywane, a niepewne stany odrzucane. Opcjonalne wtyczki przypięte przez SHA-256. Lokalna telemetria domyślnie wyłączona.

[Pełna instrukcja (angielski)](../../README.md) · [Manifest](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Bezpieczeństwo](../SECURITY.md) · [Weryfikacja](../VERIFICATION.md) · [Licencja MIT](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
