# Tests and qualification

Test runners live here. Test inputs live in `tests/`, including [minimal.toml](../tests/minimal.toml). Choose tests based on changed behavior and retain evidence.

- Studio: [test-unified-workspace-browser.mjs](test-unified-workspace-browser.mjs); installer: [test-installer-layout-browser.mjs](test-installer-layout-browser.mjs); accessibility: [test-ui-a11y.mjs](test-ui-a11y.mjs), [test-ui-contrast.mjs](test-ui-contrast.mjs); preview/recovery: [test-virtual-preview.mjs](test-virtual-preview.mjs), [test-studio-recovery.mjs](test-studio-recovery.mjs).
- Packaging: [test-portable-packaging.py](test-portable-packaging.py), [test-stage-release-receipt.py](test-stage-release-receipt.py), [test_standard_msi.py](test_standard_msi.py). Use the exact current CI commands.
- Native integration: [test-cli-mcp.ps1](test-cli-mcp.ps1), [test-install-upgrade.ps1](test-install-upgrade.ps1), [test-portable-launcher.ps1](test-portable-launcher.ps1), [test-released-predecessor.ps1](test-released-predecessor.ps1), [test-default-shortcut.ps1](test-default-shortcut.ps1). Use a safe isolated Windows 11 guest when required, synthetic data, and verified restoration.

Authority: [AGENTS.md](../AGENTS.md), [VERIFICATION.md](../docs/VERIFICATION.md), [WIZARD-LAYOUT-FIXTURES.md](../docs/WIZARD-LAYOUT-FIXTURES.md), [rust-checks.yml](../.github/workflows/rust-checks.yml). Mock-browser assertions do not substitute for native interface, package lifecycle, or platform gates.
