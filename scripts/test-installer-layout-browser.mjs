// Exercise the production wizard DOM and CSS, with native calls stubbed.
// No package is run, no installer action is performed, and no page uses the network.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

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

async function assertInstallerTheme(page, style, color) {
  const proof = await page.evaluate(() => {
    const body = getComputedStyle(document.body);
    const luminance = rgb => {
      const values = rgb.match(/[\d.]+/g).slice(0, 3).map(Number).map(x => x / 255)
        .map(x => x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
      return values[0] * .2126 + values[1] * .7152 + values[2] * .0722;
    };
    const contrast = (a, b) => (Math.max(luminance(a), luminance(b)) + .05) / (Math.min(luminance(a), luminance(b)) + .05);
    const panel = getComputedStyle(document.querySelector('.installer-content'));
    const heading = getComputedStyle(document.querySelector('.installer-step h1'));
    const sidebar = getComputedStyle(document.querySelector('.installer-sidebar'));
    const button = document.querySelector('.installer-step .primary');
    const primary = button ? getComputedStyle(button) : null;
    return { style: document.body.dataset.installerStyle, color: document.documentElement.dataset.colorMode,
      panel: panel.backgroundColor, foreground: heading.color, contrast: contrast(panel.backgroundColor, heading.color),
      gradient: sidebar.backgroundImage, primaryGradient: primary?.backgroundImage,
      primaryContrast: primary ? contrast(primary.backgroundColor, primary.color) : null };
  });
  assert.equal(proof.style, style);
  assert.equal(proof.color, color);
  assert.ok(proof.contrast >= 4.5, JSON.stringify(proof));
  if (style === 'minimal') {
    assert.equal(proof.gradient, 'none');
    assert.equal(proof.panel, color === 'dark' ? 'rgb(24, 24, 27)' : 'rgb(255, 255, 255)');
    if (color === 'dark') assert.equal(proof.foreground, 'rgb(255, 255, 255)');
    if (proof.primaryGradient !== undefined) {
      assert.equal(proof.primaryGradient, 'none');
      assert.ok(proof.primaryContrast >= 4.5, JSON.stringify(proof));
    }
  } else assert.match(proof.gradient, /gradient/);
}

try {
  for (const [width, height, scale, tall] of [
    [822, 602, 1, false], [760, 560, 1, false],
    [548, 401, 1.5, true], [430, 322, 2, true],
  ]) {
    const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, colorScheme: 'light' });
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
    await context.addInitScript(({ tall, width }) => {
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
            name: 'Optional component ' + i, description: 'Ordinary test data. '.repeat(12) }))],
        files: [{ size: 300000 }], actions: [],
      };
      if (width === 760) manifest.theme = { name: 'minimal', mode: 'light' };
      if (width === 548) manifest.theme = { name: 'nord', mode: 'dark' };
      if (width === 430) manifest.theme = { name: 'minimal', mode: 'system' };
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
    }, { tall, width });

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
    await assertInstallerTheme(page, width === 548 ? 'legacy' : 'minimal', width === 760 || width === 430 ? 'light' : 'dark');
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
      const control = page.locator('#component-optional-11');
      await control.check();
      assert.equal(await control.evaluate(el => document.activeElement === el), true);
    }
    await page.locator(primary).click();
    await check('location');
    const startup = page.getByRole('checkbox', { name: /^Start TrayPad at login/ });
    assert.equal(await startup.isChecked(), false);
    if (tall) assert.ok(await page.locator(scroller).evaluate(el => el.scrollHeight > el.clientHeight));
    else await reachable(page, '#launch-after');
    await startup.check();
    await check('location scrolled');
    if (evidence) await page.screenshot({ path: path.join(evidence, 'location-' + width + 'x' + height + '.png') });
    await page.locator(primary).click();
    await check('review');
    await page.getByRole('button', { name: 'Back', exact: true }).click();
    assert.equal(await startup.isChecked(), true);
    await page.locator(primary).click();
    await page.locator(primary).click();
    await check('progress', false);
    assert.equal(await page.locator(exit).isDisabled(), true);
    const call = await page.evaluate(() => testCalls.find(([command]) => command === 'start_install')[1]);
    assert.equal(call.request.shortcuts['startup:Start TrayPad at login'], true);
    assert.deepEqual(call.request.explicitShortcutChanges, ['startup:Start TrayPad at login']);
    await page.evaluate(() => finishStub({ success: true, installedFiles: 1, installedBytes: 1 }));
    await page.getByRole('button', { name: 'Finish', exact: true }).waitFor();
    await check('finish');
    assert.equal(await page.locator(exit).isEnabled(), true);
    await context.close();
    console.log('PASS: ' + width + '×' + height + ' at DPR ' + scale + ', ' + (tall ? 'long package' : 'TrayPad'));
  }
  for (const scenario of ['ready', 'refused', 'reviewRequired', 'loadFailed']) {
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
      const upgradeReview = scenario === 'reviewRequired'
        ? { status: 'reviewRequired', reason: 'Signer changed; review before installation.', previous: { directory: 'C:/Fixture', components: ['core'], shortcuts: { 'desktop:Shared': false, 'startup:Shared': true } } }
        : { status: 'ready', previousVersion: '1.0.0', directory: 'C:/Fixture', components: ['core'], shortcuts: { 'desktop:Shared': true, 'startup:Shared': false } };
      globalThis.__TAURI__ = { core: { invoke: async (command, args) => {
        testCalls.push([command, args]);
        if (command === 'load_package' && scenario === 'loadFailed') return new Promise((resolve, reject) => { globalThis.rejectLoad = reject; });
        if (command === 'reveal_startup_window') globalThis.firstPresented = { route: args.route, mode: document.body.dataset.mode, compilerHidden: document.querySelector('#compiler-view').hidden, heading: document.querySelector('#installer-step h1')?.textContent, progress: document.body.dataset.progressUpgrade === 'true' };
        if (command === 'start_progress_upgrade') return new Promise((resolve, reject) => { globalThis.finishUpdate = resolve; globalThis.rejectUpdate = reject; });
        if (command === 'start_install') return { success: true, installedFiles: 1, installedBytes: 1 };
        return ({ app_mode: 'installer', system_appearance: {}, load_package: { manifest, trusted: true, trust_source: 'manifest', branding: {}, upgradeReview }, close_installer_window: {} })[command];
      } } };
    }, scenario);
    const page = await context.newPage();
    await page.goto(origin + '/index.html');
    if (scenario === 'loadFailed') {
      await page.waitForFunction(() => globalThis.rejectLoad);
      assert.equal(await page.locator('body').getAttribute('data-mode'), 'boot');
      assert.equal(await page.locator('.app-shell').isVisible(), false);
      assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => cmd === 'reveal_startup_window' || cmd === 'start_progress_upgrade')), false);
      await page.evaluate(() => rejectLoad(new Error('Fixture package could not be loaded')));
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
    await assertInstallerTheme(page, 'minimal', 'dark');
    assert.equal(await page.evaluate(() => testCalls.filter(([cmd]) => cmd === 'reveal_startup_window').length), 1);
    if (scenario === 'reviewRequired') {
      await page.getByText('Signer changed; review before installation.').waitFor();
      assert.equal(await page.locator('[data-action=next]').isVisible(), true);
      assert.equal(await page.evaluate(() => testCalls.some(([cmd]) => cmd === 'start_progress_upgrade')), false);
      const primary = '#installer-step .step-actions .primary';
      await page.locator(primary).click();
      await page.locator(primary).click();
      await page.locator('#shortcut-0').waitFor();
      assert.equal(await page.locator('#shortcut-0').isChecked(), false);
      assert.equal(await page.locator('#shortcut-1').isChecked(), true);
      await page.locator('#shortcut-1').uncheck();
      await page.locator(primary).click();
      await page.locator(primary).click();
      await page.waitForFunction(() => testCalls.some(([cmd]) => cmd === 'start_install'));
      const manual = await page.evaluate(() => testCalls.find(([cmd]) => cmd === 'start_install')[1].request);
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
