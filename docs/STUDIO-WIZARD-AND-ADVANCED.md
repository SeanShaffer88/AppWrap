# AppWrap Studio: Wizard and Advanced workflow

Keep a single editable project. AppWrap opens the Setup Wizard over Advanced by default. Turn this off on the first page or in **File > Preferences**. The same preferences also let New Package start the wizard if you want. **Wizard** on the toolbar always reopens it.

## Setup Wizard

Welcome is compact. Select **Next** to expand the default three-step wizard:

1. **Choose Files.** Pick the folder that contains your app. AppWrap lists what it will include for a new package. The subfolder checkbox controls what appears. For an existing project, selecting a folder or filtering its contents does not remove previously declared files.
2. **Name Your App.** Add the name, publisher, description, and version. AppWrap can suggest the main executable when the choice is clear. Select **Do not launch an app** if the installer only carries data. A new package uses a current-user install and does not check online for updates by default.
3. **Review and Build.** Choose where to save the installer and create or select the local package integrity key here. This key verifies the package contents; it is not a Windows publisher certificate. **Build installer** is explicit, reruns the checks, and never replaces an existing output from this flow. It does not run the app or install anything.

**Review in Advanced** is the safe default and opens the same project without building. **Open Advanced** opens the editor directly for optional appearance, text, shortcuts, and PortableApps settings. The longer guided workflow is available under **View → Full Setup Wizard**. Projects that already use PortableApps retain the guided pages needed to preserve their output selection. On startup, a recovery prompt takes precedence over Setup Wizard; reopen the wizard from the toolbar. Status messages stay in place as they appear and clear.

## Advanced

The left rail has six sections: Files, Wizard Texts, Window, Options, Uninstaller, and Build. Hover or focus an icon for its label. In Files, select a file to see its state and options. Add an unlisted file before editing its destination, name, or role. The finish-page launch setting applies to the whole package and is in Shortcuts.

**Preview** shows installer screens without running them. **Test** rehearses the plan without installing. **Build** produces the output you select. The Build section shows exact artifact sizes and hashes and lets you save its local log. It does not guess file compression ratios. Finish-page preview is available beside the finish settings.

## Display

Studio starts in a larger window that fits the display's usable area without covering the taskbar. The usual Setup pages fit on a standard desktop. Long lists, optional PortableApps settings, and smaller displays can still scroll.

New AppWrap Studio profiles use AMOLED: pure black background, pure white text, deep red accents, and Segoe UI Variable with a system fallback. Classic Desktop and local custom themes remain available in Preferences. The Studio theme does not change what generated installers look like.

## Full Setup and PortableApps

In **View → Full Setup Wizard**, follow Project → Files → Shortcuts → Registry/Config → Uninstall → Installer Options → PortableApps → Build. The optional appearance and wizard text pages are available from Installer Options. The default three-step wizard is unchanged.

In Advanced, **PortableApps.com** opens the prepared-folder editor. Format validation never starts a build. Use **Check Build Readiness** for compiler pins, and **Build PAF** for a PAF-only build without changing your selected output mode. See [the workflow and option standard](WORKFLOW-PARITY.md) for limitations.
