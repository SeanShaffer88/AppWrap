# Disposable Windows 11 AppWrap Settings lab

Use an isolated Windows 11 guest only. Do not run this lab on an owner PC.
The fixture is called **AppWrap Settings Lab**, not AppWrap. It has no real
application executable or third-party installer. Use PowerShell 7 x64.

1. Match the bundle and manifest SHA-256 values from the trusted handoff.
2. In the guest, run `./Prepare-SettingsLab.ps1 -Mode Prepare -ConfirmDisposableGuest -ExpectedManifestSha256 <value>`.
3. Open **Settings > Apps > Installed apps > AppWrap Settings Lab**. Select **Uninstall**. Removal must refuse the extra note.
4. Run the same script with `-Mode Status`. Expect `ReadyForExpectedRefusal`.
5. Run it with `-Mode ParkSentinel`. It moves only the verified disposable note. Expect `ReadyForCleanRetry`.
6. Use Settings to uninstall again, then run it with `-Mode Status`. Expect `RemovedOnlyApp`. The separate profile and parked note remain.

If the outcome differs or the guest already has this fixture, stop and keep
the evidence. Revert the disposable snapshot, not a live AppWrap installation.
This bundle does not contain the official older AppWrap Setup.
