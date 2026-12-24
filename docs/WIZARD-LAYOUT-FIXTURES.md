# Generated Wizard layout fixtures

Run the production wizard in headless Chromium with a stubbed native bridge.
The test source is in this repository; nothing is installed. No package,
privileged command, native installer window, or network service is needed.

## Run

Use Node.js and an existing Playwright installation. To use an existing
Chromium browser rather than provisioning one, set both paths:

    $env:APPWRAP_PLAYWRIGHT = 'C:/qa/node_modules/playwright-core'
    $env:APPWRAP_CHROMIUM = 'C:/qa/chromium/chrome.exe'
    node scripts/test-installer-layout-browser.mjs

Set APPWRAP_WIZARD_EVIDENCE to an optional empty output directory for
location-page screenshots. Localized cases have seed-prefixed filenames.

## Coverage

Seeds **7**, **23**, and **42** generate synthetic package, component, shortcut, and
destination strings with mixed Latin and Japanese text, and long unbroken
strings that stress wrapping. The default directory is template text,
not a real machine path. The test checks at 657×481 / DPR 1.25, 548×401 /
DPR 1.5, and 430×322 / DPR 2, alongside the four existing wizard cases and
five startup/upgrade cases.

Each localized case checks stable panel and footer positions, visible and
reachable actions, and no horizontal clipping in each step's content. The
test changes the destination, toggles startup repeatedly with Space, and returns from
review and location. It verifies that the destination and chosen components survive
Back/Next navigation, that the location-qualified startup choice is explicit only
once, and that untouched desktop shortcuts stay disabled in the mocked bridge.
The fixture unit tests check deterministic generation and invalid seed handling:

    node --test scripts/test-installer-layout-fixture.mjs

DPR is a browser emulation setting, not a measurement of native Windows
scaling. Localized fixture text is input data, not a translated AppWrap UI.
These checks do not validate path resolution on disk, native keyboard or
screen-reader behavior, installation or rollback. Native qualification is
a separate release check.
