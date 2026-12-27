// Exercise the production wizard DOM and CSS, with native calls stubbed.
// No package is run, no installer action is performed, and no page uses the network.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { localizedWizardFixture } from './installer-layout-fixture.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.APPWRAP_PLAYWRIGHT || 'playwright-core');
const ui = fileURLToPath(new URL('../ui/', import.meta.url));
const origin = 'https://appwrap-wizard.test';
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png' };
const evidence = process.env.APPWRAP_WIZARD_EVIDENCE;
if (evidence) await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  executablePath: process.env.APPWRAP_CHROMIUM || undefined, headless: true,
  args: ['--disable-background-networking', '--disable-component-update', '--no-first-run'],
});

const boxesNear = (a, b, name) => {
  for (const key of Object.keys(a)) assert.ok(Math.abs(a[key] - b[key]) <= 1, name + ': ' + key + ' moved');
};

async function geometry(page, sel) {
  return page.locator(sel).evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height };
  });
}
async function reachable(page, sel) {
  assert.ok(await page.locator(sel).evaluate((el) => {
    const r = el.getBoundingClientRect();
    const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    return r.width > 0 && r.height > 0 && r.left >= 0 && r.top >= 0
      && r.right <= innerWidth && r.bottom <= innerHeight && el.contains(hit);
  }), 'Control is clipped or covered: ' + sel);
}

try {
  for (const [width, height, scale, tall, seed] of [
    [822, 602, 1, false], [760, 560, 1, false],
    [548, 401, 1.5, true], [430, 322, 2, true],
    [657, 481, 1.25, true, 7], [548, 401, 1.5, true, 23], [430, 322, 2, true, 42],
  ]) {
    const localized = seed === undefined ? null : localizedWizardFixture(seed);
    if (localized) assert.deepEqual(localizedWizardFixture(seed), localized);
    const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale });
    await context.route('**/*', async (route) => {
      try {
        const url = new URL(route.request().url());
        assert.equal(url.origin, origin);
        const file = path.resolve(ui, '.' + decodeURIComponent(url.pathname));
        const relative = path.relative(ui, file);
        assert.ok(relative && !relative.startsWith('..') && !path.isAbsolute(relative));
        await route.fulfill({ body: await readFile(file), contentType: mime[path.extname(file)] || 'text/plain' });
      } catch { await route.abort(); }
    });
    await context.addInitScript(({ tall, localized }) => {
      const shortcuts = [
        { name: 'TrayPad', location: 'start_menu', default_enabled: true },
        { name: 'TrayPad Desktop', location: 'desktop', default_enabled: true },
        ...Array.from({ length: tall ? 16 : 0 }, (_, i) => ({
          name: 'Optional desktop shortcut ' + i + ' WithAnIntentionallyLongUnbrokenNameForWrapping',
          location: 'desktop', default_enabled: false,
        })),
        { name: 'Start TrayPad at login', location: 'startup', default_enabled: false },
      ];
      const manifest = {
        package: { id: 'traypad-fixture', name: 'TrayPad', version: '1.2.0',
          publisher: 'Sean Shaffer', description: 'A bare AMOLED notepad for Windows.',
          license: { file: 'LICENSE', name: 'MIT', require_acceptance: tall } },
        install: { default_scope: 'per_user', default_dir: '{localappdata}/Programs/TrayPad',
          architectures: ['x64'], launch_after_install: true, shortcuts },
        components: [{ id: 'core', name: 'TrayPad', required: true, default: true },
          ...Array.from({ length: tall ? 12 : 0 }, (_, i) => ({ id: 'optional-' + i,
            name: 'Optional component ' + i, description: 'Ordinary test data. '.repeat(12),
            depends_on: i === 1 ? ['optional-0'] : ['core'] }))],
        files: [{ size: 300000 }], actions: [],
      };
      if (localized) {
        manifest.package.name = localized.packageName;
        manifest.package.description = localized.description;
        manifest.install.default_dir = localized.destination;
        manifest.components = manifest.components.filter(item => item.required).concat(localized.components);
        manifest.install.shortcuts = localized.shortcutNames.map(name => ({
          name, location: 'desktop', default_enabled: false,
        })).concat({ name: localized.startupName, location: 'startup', default_enabled: false });
      }
      globalThis.testCalls = [];
      globalThis.__TAURI__ = { core: { invoke: async (command, args) => {
        testCalls.push([command, args]);
        if (command === 'reveal_startup_window') globalThis.firstPresented = { route: args.route, mode: document.body.dataset.mode, compilerHidden: document.querySelector('#compiler-view').hidden, heading: document.querySelector('#installer-step h1')?.textContent };
        if (command === 'start_install') {
          return new Promise((resolve) => { globalThis.finishStub = resolve; });
        }
        if (command === 'read_asset' && args.name === 'license') {
          return { mime: 'text/plain', dataBase64: btoa(('License text with additional terms.\n').repeat(tall ? 100 : 40)) };
        }
        return ({
          app_mode: 'installer', system_appearance: {},
          load_package: { manifest, trusted: true, trust_source: 'manifest', branding: {} },
          close_installer_window: {},
        })[command];
      } } };
    }, { tall, localized });

    const page = await context.newPage();
    await page.goto(origin + '/index.html');
    const primary = '#installer-step .step-actions .primary';
    const box = '#installer-view';
    const footer = '#installer-step .step-actions';
    const scroller = '.installer-step-scroll';
    const exit = '#installer-exit';
    await page.waitForFunction(() => globalThis.firstPresented);
    assert.deepEqual(await page.evaluate(() => firstPresented), { route: 'welcome', mode: 'installer', compilerHidden: true, heading: await page.locator('#installer-step h1').textContent() });
    assert.equal(await page.evaluate(() => testCalls.filter(([cmd]) => cmd === 'reveal_startup_window').length), 1);
    await page.locator('[data-action=next]').waitFor();
    const startBox = await geometry(page, box);
    const startFooter = await geometry(page, footer);
    const startPrimary = await geometry(page, primary);
    const check = async (stage, withPrimary = true) => {
      await reachable(page, exit);
      assert.ok(await page.locator('#trust-card').isVisible(), stage + ': trust notice disappeared');
      boxesNear(await geometry(page, box), startBox, stage + ' panel');
      boxesNear(await geometry(page, footer), startFooter, stage + ' footer');
      if (withPrimary) {
        await reachable(page, primary);
        const button = await geometry(page, primary);
        boxesNear({ right: button.x + button.width, bottom: button.y + button.height },
          { right: startPrimary.x + startPrimary.width, bottom: startPrimary.y + startPrimary.height },
          stage + ' action');
      }
      assert.ok(await page.locator(scroller).evaluate(el => el.scrollWidth <= el.clientWidth + 1), stage + ': horizontal clipping');
    };
    await check('welcome');
    await page.getByRole('button', { name: 'Exit Setup' }).click();
    assert.ok(await page.evaluate(() => testCalls.some(([command]) => command === 'close_installer_window')));
    await page.locator(primary).click();
    await page.locator('#license-content').filter({ hasText: 'License text' }).waitFor();
    await check('license');
    const licenseButton = page.locator('[data-action=accept-license]');
    if (tall) {
      assert.equal(await licenseButton.isDisabled(), true);
      await page.locator('#license-content').evaluate(el => { el.scrollTop = el.scrollHeight; });
      await page.waitForFunction(() => !document.querySelector('[data-action=accept-license]').disabled);
    } else {
      assert.equal(await licenseButton.textContent(), 'Continue');
    }
    await licenseButton.click();
    await check('components');
    if (tall) {
      const control = page.locator(localized ? '#component-' + localized.components.at(-1).id : '#component-optional-11');
      if (!localized) {
        const prerequisite = page.locator('#component-optional-0');
        const dependent = page.locator('#component-optional-1');
        assert.equal(await dependent.isDisabled(), true);
        await prerequisite.check();
        assert.equal(await dependent.isChecked(), false);
        assert.equal(await dependent.isEnabled(), true);
        await dependent.check();
        await prerequisite.uncheck();
        assert.equal(await dependent.isChecked(), false);
        assert.equal(await dependent.isDisabled(), true);
        await prerequisite.check();
        assert.equal(await dependent.isChecked(), false);
        await prerequisite.uncheck();
        assert.equal(await page.locator('[data-component]:checked').count(), 1);
      }
      await control.check();
      assert.equal(await control.evaluate(el => document.activeElement === el), true);
    }
    await page.locator(primary).click();
    await check('location');
    const startupName = localized?.startupName ?? 'Start TrayPad at login';
    const startup = page.getByRole('checkbox', { name: startupName + ' Start at login', exact: true });
    assert.equal(await startup.isChecked(), false);
    if (tall) assert.ok(await page.locator(scroller).evaluate(el => el.scrollHeight > el.clientHeight));
    else await reachable(page, '#launch-after');
    const editedDirectory = localized ? localized.destination + '/\u5225\u306e\u30d5\u30a9\u30eb\u30c0\u30fc' : null;
    if (localized) {
      const directory = page.locator('#install-directory');
      assert.equal(await directory.inputValue(), localized.destination);
      await directory.fill(editedDirectory);
      await startup.focus();
      await startup.press('Space');
      assert.equal(await startup.isChecked(), true);
      // Multiple explicit toggles must retain only one location-qualified change.
      await startup.press('Space');
      assert.equal(await startup.isChecked(), false);
      await startup.press('Space');
    } else {
      await startup.check();
    }
    await check('location scrolled');
    if (evidence) await page.screenshot({ path: path.join(evidence, 'location-' + (seed === undefined ? '' : seed + '-') + width + 'x' + height + '.png') });
    await page.locator(primary).click();
    await check('review');
    await page.getByRole('button', { name: 'Back', exact: true }).click();
    assert.equal(await startup.isChecked(), true);
    if (localized) {
      assert.equal(await page.locator('#install-directory').inputValue(), editedDirectory);
      await page.getByRole('button', { name: 'Back', exact: true }).click();
      assert.equal(await page.locator('#component-' + localized.components.at(-1).id).isChecked(), true);
      await page.locator(primary).click();
      assert.equal(await page.locator('#install-directory').inputValue(), editedDirectory);
      assert.equal(await startup.isChecked(), true);
    }
    await page.locator(primary).click();
    await page.locator(primary).click();
    await check('progress', false);
    assert.equal(await page.locator(exit).isDisabled(), true);
    const call = await page.evaluate(() => testCalls.find(([command]) => command === 'start_install')[1]);
    assert.equal(call.request.shortcuts['startup:' + startupName], true);
    assert.deepEqual(call.request.explicitShortcutChanges, ['startup:' + startupName]);
    if (tall && !localized) assert.deepEqual(call.request.components.sort(), ['core', 'optional-11']);
    if (localized) {
      assert.equal(call.request.directory, editedDirectory);
      assert.equal(call.request.overrideDirectory, true);
      assert.ok(call.request.components.includes(localized.components.at(-1).id));
      assert.equal(call.request.shortcuts['desktop:' + localized.shortcutNames[0]], false);
    }
    await page.evaluate(() => finishStub({ success: true, installedFiles: 1, installedBytes: 1 }));
    await page.getByRole('button', { name: 'Finish', exact: true }).waitFor();
    await check('finish');
    assert.equal(await page.locator(exit).isEnabled(), true);
    await context.close();
    console.log('PASS: ' + width + '×' + height + ' at DPR ' + scale + ', ' + (localized ? 'localized fixture seed ' + seed : tall ? 'long package' : 'TrayPad'));
  }
  for (const scenario of ['ready', 'refused', 'reviewRequired', 'loadFailed', 'modeFailed']) {
    const context = await browser.newContext({ viewport: { width: 500, height: 281 } });
    await context.route('**/*', async (route) => {
      try {
        const url = new URL(route.request().url());
        assert.equal(url.origin, origin);
        const file = path.resolve(ui, '.' + decodeURIComponent(url.pathname));
        const relative = path.relative(ui, file);
        assert.ok(relative && !relative.startsWith('..') && !path.isAbsolute(relative));
        await route.fulfill({ body: await readFile(file), contentType: mime[path.extname(file)] || 'text/plain' });
      } catch { await route.abort(); }
    });
    await context.addInitScript((scenario) => {
      globalThis.testCalls = [];
      const manifest = {
        package: { id: 'upgrade-fixture', name: 'Synthetic fixture', version: '2.0.0', publisher: 'Fixture', license: { require_acceptance: false } },
        install: { default_scope: 'per_user', default_dir: '{localappdata}/Programs/upgrade-fixture', shortcuts: [
          { name: 'Shared', location: 'desktop', default_enabled: true }, { name: 'Shared', location: 'startup', default_enabled: true },
        ] }, components: [{ id: 'core', name: 'Core', required: true, default: true }], files: [], actions: [],
      };
      if (scenario === 'reviewRequired') {
        manifest.components[0].depends_on = ['support'];
        manifest.components.push({ id: 'support', name: 'Required support', default: false },
          { id: 'new-default', name: 'New optional default', default: true, depends_on: ['core'] });
      }
      const upgradeReview = scenario === 'reviewRequired'
        ? { status: 'reviewRequired', reason: 'Signer changed; review before installation.', previous: { directory: 'C:/Fixture', components: ['core'], shortcuts: { 'desktop:Shared': false, 'startup:Shared': true } } }
        : { status: 'ready', previousVersion: '1.0.0', directory: 'C:/Fixture', components: ['core'], shortcuts: { 'desktop:Shared': true, 'startup:Shared': false } };
      globalThis.__TAURI__ = { core: { invoke: async (command, args) => {
        testCalls.push([command, args]);
        if (command === 'app_mode' && scenario === 'modeFailed') return new Promise((resolve, reject) => { globalThis.rejectMode = reject; });
        if (command === 'load_package' && scenario === 'loadFailed') return new Promise((resolve, reject) => { globalThis.rejectLoad = reject; });
        if (command === 'reveal_startup_window') globalThis.firstPresented = { route: args.route, mode: document.body.dataset.mode, compilerHidden: document.querySelector('#compiler-view').hidden, heading: document.querySelector('#installer-step h1')?.textContent, progress: document.body.dataset.progressUpgrade === 'true' };
        if (command === 'start_progress_upgrade') return new Promise((resolve, reject) => { globalThis.finishUpdate = resolve; globalThis.rejectUpdate = reject; });
        if (command === 'start_install') return { success: true, installedFiles: 1, installedBytes: 1 };
        return ({ app_mode: 'installer', system_appearance: {}, load_package: { manifest, trusted: true, trust_source: 'manifest', branding: {}, upgradeReview }, close_installer_window: {} })[command];
      } } };
    }, scenario);
    const page = await context.newPage();
    await page.goto(origin + '/index.html');
    if (scenario === 'loadFailed' || scenario === 'modeFailed') {
      await page.waitForFunction(() => globalThis.rejectLoad || globalThis.rejectMode);
      assert.equal(await page.locator('body').getAttribute('data-mode'), 'boot');
      assert.equal(await page.locator('.app-shell').isVisible(), false);
      assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => cmd === 'reveal_startup_window' || cmd === 'start_progress_upgrade')), false);
      await page.evaluate(() => (globalThis.rejectLoad || globalThis.rejectMode)(new Error('Fixture startup could not be classified or loaded')));
      await page.waitForFunction(() => testCalls.some(([cmd]) => cmd === 'startup_failed'));
      assert.equal(await page.locator('body').getAttribute('data-mode'), 'boot');
      assert.equal(await page.locator('.app-shell').isVisible(), false);
      assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => ['reveal_startup_window', 'start_progress_upgrade', 'start_install', 'studio_environment'].includes(cmd))), false);
      await context.close();
      console.log('PASS: invalid package startup remains hidden and reports native error');
      continue;
    }
    await page.waitForFunction(() => globalThis.firstPresented);
    const first = await page.evaluate(() => firstPresented);
    assert.equal(first.route, scenario === 'reviewRequired' ? 'welcome' : 'progress');
    assert.equal(first.mode, 'installer');
    assert.equal(first.compilerHidden, true);
    assert.equal(first.progress, scenario !== 'reviewRequired');
    assert.ok(first.heading);
    assert.equal(await page.evaluate(() => testCalls.filter(([cmd]) => cmd === 'reveal_startup_window').length), 1);
    if (scenario === 'reviewRequired') {
      await page.getByText('Signer changed; review before installation.').waitFor();
      assert.equal(await page.locator('[data-action=next]').isVisible(), true);
      assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => cmd === 'start_progress_upgrade')), false);
      const primary = '#installer-step .step-actions .primary';
      await page.locator(primary).click();
      assert.equal(await page.locator('#component-support').isChecked(), true);
      assert.equal(await page.locator('#component-support').isDisabled(), true);
      assert.equal(await page.locator('#component-new-default').isChecked(), false);
      await page.locator(primary).click();
      await page.locator('#shortcut-0').waitFor();
      assert.equal(await page.locator('#shortcut-0').isChecked(), false);
      assert.equal(await page.locator('#shortcut-1').isChecked(), true);
      await page.locator('#shortcut-1').uncheck();
      await page.locator(primary).click();
      await page.locator(primary).click();
      await page.waitForFunction(() => testCalls.some(([cmd]) => cmd === 'start_install'));
      const manual = await page.evaluate(() => testCalls.find(([cmd]) => cmd === 'start_install')[1].request);
      // Support stays visibly locked as a dependency; the planner expands core.
      assert.deepEqual(manual.components.sort(), ['core']);
      assert.deepEqual(manual.explicitShortcutChanges, ['startup:Shared']);
      assert.equal(manual.shortcuts['desktop:Shared'], false);
      assert.equal(manual.shortcuts['startup:Shared'], false);
    } else {
      await page.getByRole('heading', { name: 'Updating application' }).waitFor();
      // Native 500×281 window caught a clipped auto-row after the sidebar
      // was hidden. Require the actual heading, status and progress content
      // to fit visibly inside the real scroll viewport, not merely exist.
      const compact = await page.locator('.installer-step-scroll').evaluate(el => {
        const viewport = el.getBoundingClientRect();
        const inside = selector => {
          const node = el.querySelector(selector);
          const r = node.getBoundingClientRect();
          return r.width > 0 && r.height > 0 && r.top >= viewport.top && r.bottom <= viewport.bottom && r.left >= viewport.left && r.right <= viewport.right;
        };
        return { height: viewport.height, heading: inside('h1'), status: inside('.progress-label'), hero: inside('.progress-hero') };
      });
      assert.deepEqual({ heading: compact.heading, status: compact.status, hero: compact.hero }, { heading: true, status: true, hero: true }, `clipped compact progress at ${compact.height}px`);
      assert.ok(compact.height > 145, 'compact progress scroll area must fill its single grid row');
      assert.equal(await page.locator('[data-action=next]').count(), 0);
      assert.equal(await page.locator('.installer-sidebar').isVisible(), false);
      assert.equal(await page.locator('#installer-exit').isDisabled(), true);
      await page.waitForFunction(() => testCalls.some(([cmd]) => cmd === 'start_progress_upgrade'));
      assert.ok(await page.evaluate(() => testCalls.findIndex(([cmd]) => cmd === 'prepare_startup_window') < testCalls.findIndex(([cmd]) => cmd === 'reveal_startup_window') && testCalls.findIndex(([cmd]) => cmd === 'reveal_startup_window') < testCalls.findIndex(([cmd]) => cmd === 'start_progress_upgrade')));
      const call = await page.evaluate(() => testCalls.find(([cmd]) => cmd === 'start_progress_upgrade'));
      assert.deepEqual(call[1], {}, 'DOM must not supply trust or install arguments');
      if (scenario === 'ready') {
        await page.evaluate(() => finishUpdate({ success: true }));
        await page.waitForFunction(() => testCalls.some(([cmd]) => cmd === 'close_installer_window'), null, { timeout: 5000 }).catch(async (error) => { console.error(await page.evaluate(() => ({ calls: testCalls, status: document.querySelector('#installer-step')?.innerText, toast: document.querySelector('#toast')?.innerText }))); throw error; });
      } else {
        await page.evaluate(() => rejectUpdate(new Error('The application is still running. Close it and try again.')));
        await page.getByText(/The application is still running/).first().waitFor();
        assert.equal(await page.locator('[data-action=finish]').isVisible(), true);
        assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => cmd === 'start_install')), false);
      }
    }
    await context.close();
    console.log('PASS: progress-only route ' + scenario);
  }
} finally { await browser.close(); }
