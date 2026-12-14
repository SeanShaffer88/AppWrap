# Move an older AppWrap install to the side

Use this tool for a **per-user Windows 11 x64** install of the published AppWrap 1.12.0 or 1.13.0 Setup in a custom local folder. Use only the two files from the same AppWrap release source:

- [Move-AppWrapLegacyAside.ps1](../scripts/Move-AppWrapLegacyAside.ps1)
- [AppWrapLegacyWindows.cs](../scripts/AppWrapLegacyWindows.cs)

The tool does not run the old uninstaller, delete the custom folder, or delete your files. It moves the verified old AppWrap.exe and the verified Installed Apps entry to reversible hold names. It leaves the old project files, app data, and other files in place. The new Setup still refuses to install while an active old entry is present.

## Before you start

1. Make a backup of your projects. This is important if you store files inside the old installation folder.
2. Close AppWrap and all Setup windows.
3. Find the **exact** custom installation folder. Do not specify its parent folder. Do not use the standard AppWrap folder, a network folder, or a linked folder.
4. Open 64-bit PowerShell as the same Windows user who installed AppWrap. Do not run as a different user. Follow your normal rules for running scripts.

## Preview and migrate

Preview the selected folder first:

~~~powershell
.\Move-AppWrapLegacyAside.ps1 -InstallFolder 'D:\Tools\AppWrap'
~~~

The preview makes no changes. It must show **Ready** and the correct version and folder. If the tool refuses, stop. Do not delete the old folder or Installed Apps entry by hand.

When the preview is correct:

~~~powershell
.\Move-AppWrapLegacyAside.ps1 -InstallFolder 'D:\Tools\AppWrap' -Action Retire -Confirm
~~~

After the result shows **Retired**, run the verified new AppWrap Setup. Use its standard current-user location. Do not use a force option. Keep the old folder if it contains projects. Old shortcuts may still point to the retired folder; use the new AppWrap shortcut.

## Restore the old copy

If the new Setup fails, or if you need to roll back, first confirm that there is no active new installation. If the new app is installed, remove **the new app** through Windows Settings. Do not clear the old hold by hand.

~~~powershell
.\Move-AppWrapLegacyAside.ps1 -InstallFolder 'D:\Tools\AppWrap' -Action Restore -Confirm
~~~

The old executable and Installed Apps entry return to their prior names. If power goes off while the tool runs, preview again. **Interrupted** means the program has a hold name, but its installed-app entry did not move or was not hidden. Run Restore before you try again. Do not run the new Setup until the tool reports **Retired**. If a file or entry has changed, the tool stops rather than guessing.

## Safety boundary

The tool checks the explicit folder, the current user's installed-app entry, and the old receipt. These details must agree. It also verifies the executable against the payload digest and the old Setup image against the published digest. It rejects different versions, modified executables, machine-wide entries, linked folders and files, conflicting copies, and a busy old process. Windows renames the verified executable by its open file handle and cannot overwrite the destination.

PortableApps copies, machine-wide installs, unsupported versions, and manual or damaged registrations are not supported. This is not an in-place upgrade. Product packaging, release hashes, and platform checks remain separate.

