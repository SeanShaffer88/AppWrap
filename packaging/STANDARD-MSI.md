# AppWrap standard MSI

The standard Windows Installer package installs AppWrap Studio for the current
user on Windows 11 x64. It does not change PortableApps, the Sample installer,
or installers that Studio creates.

## Install or remove Studio

1. Close AppWrap Studio. Save open projects before you close the app.
2. Open the verified AppWrap MSI. It installs in
   %LOCALAPPDATA%\AppWrap Studio. It does not change Windows security
   settings or install WebView2.
3. After setup closes, open **AppWrap Studio** from Start or the desktop.
   If Studio reports that WebView2 is not available, install the official
   Microsoft WebView2 Runtime by the normal approved method.

To remove Studio, open **Settings > Apps > Installed apps**. Find **AppWrap**
and select **Uninstall**. Removal keeps preferences, recovery data, and project
files. It also keeps files that the package did not install. There is no
separate AppWrap uninstaller executable or remove-data option.

For a quiet install or removal, use Windows Installer. Run it as the same
Windows user who uses Studio. Replace the MSI file name with the verified file
for that version. Open the log if the command does not return 0. A restart
request is not a clean-removal result for release validation.

~~~powershell
msiexec.exe /i "AppWrap-v1.14.0-x64-Setup.msi" /qn /norestart /L*v "AppWrap-install.log"
msiexec.exe /x "AppWrap-v1.14.0-x64-Setup.msi" /qn /norestart /L*v "AppWrap-remove.log"
~~~

## Move from the older EXE package

The first MSI does not update the older EXE package in place. The MSI refuses
to install if it detects the older registration or the older program at its
usual per-user location. It does not run the old uninstaller, move files, or
edit the old registration. The old and new program folders are different.
Studio still uses the same user data locations.

1. Save current work. Make a separate copy of your projects, especially files
   below the old program folder. Keep your verified older Setup if you want to
   go back.
2. If the old copy is the default current-user install, use its **Uninstall**
   entry in **Settings > Apps > Installed apps**. Select the option to keep
   data if the old uninstaller asks about it. Do not continue if it reports an
   error or cannot identify the old install.
3. For a published 1.12.0 or 1.13.0 current-user **custom-folder** install, see
   [the separate move-aside instructions](../docs/LEGACY-CUSTOM-MIGRATION.md).
   Do not use them for a machine-wide, damaged, unknown, or different version.
   This MSI never runs that tool.
4. If the MSI still refuses, do not delete files or registry entries to force
   it. Keep the old files and installation log. Resolve the older installation
   first, or keep using its verified release.

To go back after a default-folder migration, remove the MSI from Windows
Settings first. Then install the verified older Setup. If you moved a supported
custom-folder copy aside, remove the MSI first and follow the separate **Restore**
procedure. Preferences created by a newer Studio build may not be readable by
an older build. Keep your backup.

The guard checks known locations and registrations. It is not a disk-wide
search for copies that were moved or copied by hand.

## Build and verify the MSI

Build Studio for Windows x64. Use the approved WiX command-line tool and the
runtime and loader hashes from the exact reviewed build. Point to a new output
folder outside the clean source worktree. This script does not fetch any tool,
sign a package, install it, or publish it.

~~~powershell
python scripts/build_standard_msi.py --source $commit --wix $wix --wix-sha256 $wixSha --runtime $studio --runtime-sha256 $studioSha --webview2-loader $loader --webview2-loader-sha256 $loaderSha --out-dir $newOutput
~~~

The output has the MSI, complete file hashes, inputs, and a WiX build log.
Windows Installer uses fixed per-user file components. It installs the new
files before it removes the prior MSI in the same transaction. It also rejects
a lower MSI version. The package has no
script, custom action, external uninstaller, or post-install program launch.
An MSI uses three numeric version fields. Release only one reviewed package
for a given version. Before publication, verify the exact new MSI on Windows
11 x64, including existing EXE refusal, removal with data kept, and upgrade
and rollback. Do not reuse EXE installer proof for these checks.

The staging workflow builds the MSI in a clean packaging worktree. It verifies
the embedded files again and checks that the Studio and WebView2 loader match
the PortableApps payload. It checks the Sample signature separately. Only the
MSI, PortableApps installer, and Sample Setup are deliverables. The Sample
publisher key does not apply to the MSI.
