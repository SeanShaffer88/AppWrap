# AppWrap Studio: Wizard and Advanced workflow

Keep a single editable project. AppWrap opens the Setup Wizard over Advanced by default. Turn this off on the first page or in **File > Preferences**. The same preferences also let New Package start the wizard if you want. **Wizard** on the toolbar always reopens it.

## Setup Wizard

Welcome is compact. Select **Next** to expand the wizard and start with the source folder. Confirmation messages stay in a fixed status area so they do not move the page or its controls. The subfolder box filters which files appear and can be included; changing it never removes existing files from the package. Then check project identity, installer appearance and page text, destination, shortcuts, uninstaller, and optional PortableApps output.

Choose the installer filename with **Choose Setup output**. AppWrap does not assume a folder or replace an existing installer without review.

At the end, press **Enter** or choose **Review in Advanced** to return to the same project. This does not save, build, or install anything. **Build Now** is a separate choice that uses the existing output review, validation, signing, and overwrite checks.

## Advanced

The left rail has six sections: Files, Wizard Texts, Window, Options, Uninstaller, and Build. Hover or focus an icon for its label. In Files, select a file to see its state and options. Add an unlisted file before editing its destination, name, or role. The finish-page launch setting applies to the whole package and is in Shortcuts.

**Preview** shows installer screens without running them. **Test** rehearses the plan without installing. **Build** produces the output you select. The Build section shows exact artifact sizes and hashes and lets you save its local log. It does not guess file compression ratios. Finish-page preview is available beside the finish settings.

## Display

Studio starts in a larger window that fits the display's usable area without covering the taskbar. The usual Setup pages fit on a standard desktop. Long lists, optional PortableApps settings, and smaller displays can still scroll.

New AppWrap Studio profiles use AMOLED: pure black background, pure white text, deep red accents, and Segoe UI Variable with a system fallback. Classic Desktop and local custom themes remain available in Preferences. The Studio theme does not change what generated installers look like.
