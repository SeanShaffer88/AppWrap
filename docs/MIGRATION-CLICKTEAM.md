# Switch from Clickteam Install Creator

Use this guide for **Install Creator** and **Install Creator Pro**. AppWrap does not open their project files or convert a finished Clickteam installer into a project. You can rebuild an installer from the files that it ships. Keep the original project and installer.

## Start with your app files

1. Copy the folder that your old installer uses into a new staging folder. Use the app files, not the old Setup EXE. Keep each subfolder and leave the original alone.
2. In AppWrap, open a starter project in **Basic**. Set the app name and version. In **Files**, select the staging folder and choose **Include all files**. Review every file that AppWrap adds. Remove development files and build files that must not ship.
3. Open the old project in Clickteam and compare its settings with the new AppWrap project. Use the table below. Do not add an old action unless you know what it does and need it.

| Compare | Check in AppWrap |
| --- | --- |
| Install location and scope | In **Installation Options**, confirm the old and new paths and whether the install is for one user or all users. Do not change scope by accident. |
| File destinations and replacements | In **Files**, check subfolders, optional files, and which settings or user files must stay. Do not assume that a matching file name proves matching behavior. |
| Shortcuts | In **Shortcuts**, compare the name, target, arguments, and working folder. |
| Artwork and text | In **Appearance** and **Welcome & Text Pages**, use your own icon, artwork, and license text. Preview the new screens. |
| Extra actions | Review registry and INI writes, file registration, launch actions, and network downloads separately. Do not run commands from the old project to learn what they do. |
| Install Creator Pro features | Review multiple install choices, serial codes, files kept outside the installer, and downloads. Rebuild and test each feature you need. Do not assume it carries over. |

Use the [source scan](CLI.md#analysis-scanning-and-receipts) if you want a file list for review before you build:

```powershell
AppWrap.exe --cli scan 'C:\Build\MyApp-Staging' --json
```

The scan does not recover Clickteam settings or app identity. If you only have the old Setup EXE, keep it for testing and get the original app files or build output. Do not run that installer on your main PC just to recover files.

## Test before you replace the old installer

- Build to a new output name in **Build & Test**. Confirm a clean install on disposable Windows.
- In a separate test, start from the exact old installer that users have. Add sample settings and files, then test the new installer. Check that settings stay, there is one correct **Installed Apps** entry, and the app still starts.
- Check uninstall and what remains afterward. If you support unattended deployment, test the old automation against the new command-line options before you switch.
- If any check fails or was not run, label the upgrade unverified. Keep the previous installer.

Sources: [Clickteam Install Creator](https://shop.clickteam.com/usa/tool/20-install-creator.html) · [Install Creator Pro](https://shop.clickteam.com/usa/tool/13-install-creator-pro.html).
