// Browser-only regression: serve the shipped UI with fixture responses.
// No AppWrap executable, installer, project, or external site is opened.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.APPWRAP_PLAYWRIGHT || 'playwright-core');
const ui = fileURLToPath(new URL('../ui/', import.meta.url));
const origin = 'https://appwrap-test.invalid';
const types = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png' };
const evidence = process.env.APPWRAP_THEME_EVIDENCE;
if (evidence) await mkdir(evidence, { recursive: true });

const browser = await chromium.launch({
  executablePath: process.env.APPWRAP_CHROMIUM || undefined,
  headless: true,
  args: ['--disable-background-networking', '--disable-component-update', '--no-first-run'],
});

async function fixture(mode, media = {}, manifestTheme = null, studioTheme = null) {
  const viewport = mode === 'uninstall' ? { width: 520, height: 400 } : { width: 900, height: 650 };
  const context = await browser.newContext({ viewport, ...media });
  await context.route('**/*', async (route) => {
    try {
      const url = new URL(route.request().url());
      assert.equal(url.origin, origin);
      const file = path.resolve(ui, '.' + decodeURIComponent(url.pathname));
      const relative = path.relative(ui, file);
      assert.ok(relative && !relative.startsWith('..') && !path.isAbsolute(relative));
      await route.fulfill({ body: await readFile(file), contentType: types[path.extname(file)] || 'text/plain' });
    } catch { await route.abort(); }
  });
  await context.addInitScript(({ mode, manifestTheme, studioTheme }) => {
    const manifest = {
      package: { id: 'appwrap-theme-fixture', name: 'AppWrap Theme Fixture', version: '1.0.0', description: 'Read-only appearance fixture.' },
      install: { default_scope: 'per_user', shortcuts: [], launch_after_install: false },
      components: [{ id: 'core', name: 'Main files', required: true }],
      files: [],
      actions: [],
      theme: manifestTheme,
    };
    if (mode === 'compiler' && studioTheme && !localStorage.getItem('appwrap.theme')) {
      localStorage.setItem('appwrap.theme', studioTheme);
    }
    if (mode === 'installer') {
      // An old Studio preference must not leak into an installer window.
      localStorage.setItem('appwrap.theme', 'amoled');
    }
    globalThis.__TAURI__ = { core: { invoke: async (command, args) => {
      if (command === 'validate_manifest' && args?.format === 'json') {
        return { ...manifest, ...JSON.parse(args.manifestText) };
      }
      const fixtures = {
        app_mode: mode,
        system_appearance: { accent: '#c87523' },
        validate_manifest: manifest,
        load_package: { manifest, trusted: false, branding: {} },
        uninstall_window_target: { name: 'AppWrap Theme Fixture', version: '1.0.0', installRoot: 'C:\\Fixture' },
      };
      if (!Object.hasOwn(fixtures, command)) throw new Error('No native action in this fixture: ' + command);
      return fixtures[command];
    } } };
  }, { mode, manifestTheme, studioTheme });
  return context;
}

const selectors = {
  compiler: ['#compiler-view', '#package-id', '.toolbar-button', '.caption-title', 'select'],
  installer: ['#installer-view', '#installer-step', '#installer-step .button.primary', '#installer-step h1', '#installer-step .button.primary'],
  uninstall: ['#main-content', '#target-location', '#confirm-uninstall', '#remove-heading', '#confirm-uninstall'],
};
const gray = (color) => {
  const components = color.match(/\d+(?:\.\d+)?/g);
  assert.ok(components && components.length >= 3, 'Expected an RGB color: ' + color);
  return components.slice(0, 3).map((n) => {
    const x = Number(n) / 255;
    return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  }).reduce((sum, channel, i) => sum + channel * [0.2126, 0.7152, 0.0722][i], 0);
};
const contrast = (a, b) => (Math.max(gray(a), gray(b)) + .05) / (Math.min(gray(a), gray(b)) + .05);

async function load(context, mode) {
  const page = await context.newPage();
  await page.goto(origin + (mode === 'uninstall' ? '/uninstall.html' : '/index.html'));
  await page.locator(selectors[mode][0]).waitFor({ state: 'visible' });
  if (mode === 'compiler') {
    const welcome = page.getByRole('dialog', { name: 'Setup Wizard', exact: true });
    await welcome.getByRole('button', { name: 'Open Advanced' }).click();
    await welcome.waitFor({ state: 'hidden' });
    await page.getByRole('button', {name: 'Options', exact: true}).click();
    await page.getByRole('button', {name: 'Project Definition', exact: true}).click();
    assert.equal(await page.locator('.layout-gallery').count(), 0);
  }
  if (mode === 'installer') await page.locator('#installer-step h1').waitFor({ state: 'visible' });
  if (mode === 'uninstall') await page.locator('#confirm-uninstall:enabled').waitFor({ state: 'visible' });
  return page;
}

async function paints(page, mode) {
  const [, input, button, heading, control] = selectors[mode];
  return page.evaluate(({ input, button, heading, control, mode }) => {
    const css = (selector) => getComputedStyle(document.querySelector(selector));
    const base = css(mode === 'installer' ? '#installer-step' : mode === 'uninstall' ? 'main' : 'body');
    const ancestor = mode === 'installer' ? css('.installer-content') : base;
    const buttonCss = css(button);
    return {
      scheme: css('html').colorScheme,
      heading: css(heading).color, surface: ancestor.backgroundColor,
      inputColor: css(input).color, inputBackground: css(input).backgroundColor,
      buttonColor: buttonCss.color, buttonPaint: buttonCss.backgroundImage,
      buttonOutline: buttonCss.outlineStyle, buttonOutlineWidth: buttonCss.outlineWidth,
      appearance: css(control).appearance,
      reduced: css(control).transitionDuration,
    };
  }, { input, button, heading, control, mode });
}

try {
  const amoled = await fixture('compiler', { colorScheme: 'light' });
  const amoledPage = await load(amoled, 'compiler');
  const appearance = await paints(amoledPage, 'compiler');
  assert.equal(appearance.scheme, 'dark');
  assert.equal(appearance.surface, 'rgb(0, 0, 0)');
  for (const key of ['heading', 'inputColor', 'buttonColor']) assert.equal(appearance[key], 'rgb(255, 255, 255)');
  const detail = await amoledPage.evaluate(() => {
    const css = (selector, pseudo) => getComputedStyle(document.querySelector(selector), pseudo);
    const disabled = document.querySelector('button.toolbar-button');
    disabled.disabled = true;
    const computed = {
      text: getComputedStyle(disabled).color,
      opacity: getComputedStyle(disabled).opacity,
      font: css('body').fontFamily,
      help: css('#preferences-description').color,
      status: css('#compiler-status').color,
      placeholder: css('#package-id', '::placeholder').color,
      placeholderOpacity: css('#package-id', '::placeholder').opacity,
      accent: css('html').getPropertyValue('--accent-button').trim(),
    };
    disabled.disabled = false;
    return computed;
  });
  assert.match(detail.font, /Segoe UI Variable Text/);
  assert.equal(detail.accent, '#8b1837');
  for (const key of ['text', 'help', 'status', 'placeholder']) assert.equal(detail[key], 'rgb(255, 255, 255)', key);
  for (const key of ['opacity', 'placeholderOpacity']) assert.equal(detail[key], '1', key);
  if (evidence) await amoledPage.screenshot({ path: path.join(evidence, 'compiler-amoled.png') });
  const chooseAppearance = async (value) => {
    await amoledPage.locator('#menu-help-button').click();
    await amoledPage.locator('#menu-preferences').click();
    await amoledPage.getByLabel('Editor theme', { exact: true }).selectOption(value);
    await amoledPage.getByRole('button', { name: 'Close preferences' }).click();
  };
  await chooseAppearance('classic');
  await amoledPage.reload();
  await amoledPage.waitForFunction(() => document.documentElement.dataset.theme === 'classic');
  assert.equal(await amoledPage.evaluate(() => document.documentElement.dataset.colorMode), 'light');
  const reopenedWizard = amoledPage.getByRole('dialog', { name: 'Setup Wizard', exact: true });
  await reopenedWizard.getByRole('button', { name: 'Open Advanced' }).click();
  await chooseAppearance('amoled');
  await amoledPage.reload();
  await amoledPage.waitForFunction(() => document.documentElement.dataset.theme === 'amoled');
  await amoled.close();
  console.log('Studio AMOLED: black canvas, pure white labels and inactive text, readable font, and persisted theme choices');

  for (const mode of ['compiler', 'installer', 'uninstall']) {
    for (const scheme of ['light', 'dark']) {
      const context = await fixture(mode, { colorScheme: scheme }, null, 'classic');
      const page = await load(context, mode);
      const button = page.locator(selectors[mode][2]).first();
      await page.keyboard.press('Tab');
      await button.focus();
      const colors = await paints(page, mode);
      assert.equal(colors.scheme, scheme, mode);
      assert.ok(contrast(colors.heading, colors.surface) >= 4.5, JSON.stringify({mode, scheme, colors}));
      if (mode === 'compiler') {
        assert.ok(contrast(colors.inputColor, colors.inputBackground) >= 4.5, JSON.stringify(colors));
      }
      assert.ok(colors.buttonPaint.startsWith('linear-gradient('), JSON.stringify(colors));
      for (const paint of colors.buttonPaint.match(/rgb\([^)]+\)/g) || []) {
        assert.ok(contrast(colors.buttonColor, paint) >= 4.5, JSON.stringify(colors));
      }
      assert.ok(colors.buttonOutline === 'solid' && parseFloat(colors.buttonOutlineWidth) >= 2, JSON.stringify(colors));
      if (evidence) await page.screenshot({ path: path.join(evidence, mode + '-' + scheme + '.png') });
      if (evidence && mode !== 'compiler' && scheme === 'dark') {
        // Preview real artwork in the exact view without invoking Setup or
        // removal. A synthetic ribbon value is display evidence only.
        await page.evaluate((mode) => {
          const host = mode === 'installer'
            ? document.getElementById('installer-step').appendChild(document.createElement('div'))
            : document.getElementById('removal-ribbon-mount');
          if (mode === 'uninstall') {
            document.getElementById('removal-progress-slot').hidden = false;
            document.getElementById('removal-progress').hidden = true;
            document.getElementById('remove-status').textContent = 'Appearance preview. No files were removed.';
          }
          host.hidden = false;
          host.innerHTML = AppWrapRibbon.markup('browser-preview-ribbon', {
            direction: mode === 'uninstall' ? 'unwrap' : 'wrap', percent: 42,
          });
        }, mode);
        await page.screenshot({ path: path.join(evidence, mode + '-ribbon-preview.png') });
      }
      if (scheme === 'light') {
        await page.emulateMedia({ colorScheme: 'dark' });
        await page.waitForFunction(() => document.documentElement.dataset.colorMode === 'dark');
      }
      console.log(mode + ' ' + scheme + ': contrast, finish, visible keyboard focus');
      await context.close();
    }

    const context = await fixture(mode, { colorScheme: 'dark', forcedColors: 'active', reducedMotion: 'reduce' });
    const page = await load(context, mode);
    await page.keyboard.press('Tab');
    await page.locator(selectors[mode][2]).first().focus();
    const colors = await paints(page, mode);
    assert.equal(colors.buttonPaint, 'none');
    assert.ok(contrast(colors.heading, colors.surface) >= 4.5, JSON.stringify({mode, colors}));
    assert.ok(colors.buttonOutline === 'solid' && parseFloat(colors.buttonOutlineWidth) >= 2, JSON.stringify(colors));
    if (mode === 'compiler' || mode === 'uninstall') assert.notEqual(colors.appearance, 'none', JSON.stringify(colors));
    if (mode === 'compiler') {
      const selection = await page.evaluate(() => {
        const active = document.querySelector('.studio-rail-button[aria-current]');
        return {
          text: getComputedStyle(active.querySelector('svg')).color,
          fill: getComputedStyle(active).backgroundColor,
          childFill: getComputedStyle(active.querySelector('svg')).backgroundColor,
          forcedAdjust: getComputedStyle(active).forcedColorAdjust,
        };
      });
      assert.ok(contrast(selection.text, selection.fill) >= 4.5, JSON.stringify(selection));
      assert.equal(selection.childFill, 'rgba(0, 0, 0, 0)');
      assert.equal(selection.forcedAdjust, 'none');
    }
    const ribbon = await page.evaluate((mode) => {
      const host = document.createElement('div');
      host.innerHTML = AppWrapRibbon.markup('browser-test-ribbon', {
        direction: mode === 'uninstall' ? 'unwrap' : 'wrap', percent: 42,
      });
      (mode === 'uninstall' ? document.getElementById('main-content') : document.body).append(host);
      return {
        art: getComputedStyle(host.querySelector('.ribbon-art')).display,
        progress: getComputedStyle(host.querySelector('progress')).opacity,
        value: host.querySelector('progress').value,
        motion: getComputedStyle(host.querySelector('.ribbon-reveal')).transitionDuration,
      };
    }, mode);
    assert.deepEqual(ribbon, { art: 'none', progress: '1', value: 42, motion: '0s' });
    if (evidence) await page.screenshot({ path: path.join(evidence, mode + '-forced-colors.png') });
    console.log(mode + ' forced colors: native palette, focus, numeric ribbon, no transition');
    await context.close();
  }

  for (const scheme of ['light', 'dark']) {
    const context = await fixture('installer', { colorScheme: scheme === 'dark' ? 'light' : 'dark' }, {
      mode: scheme, name: 'nord', use_system_accent: false,
    });
    const page = await load(context, 'installer');
    assert.deepEqual(await page.evaluate(() => [
      document.documentElement.dataset.colorMode,
      document.documentElement.dataset.theme,
      document.documentElement.style.getPropertyValue('--system-accent'),
    ]), [scheme, 'classic', '']);
    await context.close();
  }
  console.log('Setup: package picks light/dark without loading legacy names, Studio preferences, or disabled accents');


  const authoring = await fixture('compiler', { colorScheme: 'dark' });
  const author = await load(authoring, 'compiler');
  await author.getByRole('button', { name: 'Installation', exact: true }).click();
  const directory = author.locator('#install-dir');
  await directory.waitFor({ state: 'visible' });
  await directory.fill('{localappdata}\\Programs\\Old');
  await directory.evaluate((node) => node.setSelectionRange(node.value.length - 3, node.value.length));
  await author.locator('#install-dir-macro').selectOption('{app.id}');
  await author.locator('#install-dir-insert').click();
  assert.equal(await directory.inputValue(), '{localappdata}\\Programs\\{app.id}');
  assert.ok(await directory.evaluate((node) => document.activeElement === node));
  assert.match(await author.locator('#manifest-editor').inputValue(), /default_dir.+localappdata/);
  const project = {
    package: { id: 'fixture', name: 'Latest draft', version: '1.2.3', description: 'Preview only' },
    install: { default_scope: 'per_user', default_dir: '{localappdata}\\New\\{app.id}' },
  };
  // Fixture validation models a newly returned manifest, not a saved or built project.
  await author.evaluate((draft) => {
    document.getElementById('manifest-format').value = 'json';
    document.getElementById('manifest-editor').value = JSON.stringify(draft);
  }, project);
  const location = author.getByRole('button', { name: 'Preview location' });
  await location.click();
  const dialog = author.getByRole('dialog', { name: 'Setup preview' });
  await dialog.getByRole('heading', { name: 'Installation location' }).waitFor();
  assert.equal(await dialog.locator('[aria-current="step"]').getAttribute('data-journey'), 'path');
  assert.equal(await dialog.getByLabel('Destination folder').inputValue(), '{localappdata}\\New\\fixture');
  await dialog.getByRole('button', { name: '1. Welcome' }).click();
  await dialog.getByRole('heading', { name: 'Install Latest draft' }).waitFor();
  await author.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  assert.ok(await location.evaluate((node) => document.activeElement === node));
  await author.getByRole('button', { name: 'Wizard Texts', exact: true }).click();
  await author.locator('#wizard-pages').selectOption('finish');
  await author.getByRole('button', { name: 'Preview selected page' }).click();
  await dialog.getByRole('heading', { name: 'Installation complete' }).waitFor();
  assert.equal(await dialog.locator('[aria-current="step"]').getAttribute('data-journey'), 'finish');
  await author.keyboard.press('Escape');
  await author.locator('#wizard-pages').selectOption('license');
  await author.getByRole('button', { name: 'Preview selected page' }).click();
  await dialog.getByText('No license file is set. The installer skips this screen.').waitFor();
  await author.setViewportSize({ width: 590, height: 600 });
  assert.equal(await dialog.locator('.journey-layout').evaluate((node) => getComputedStyle(node).gridTemplateColumns.split(' ').length), 1);
  if (evidence) await author.screenshot({ path: path.join(evidence, 'authoring-page-preview.png') });
  await author.keyboard.press('Escape');
  await author.evaluate(() => { document.getElementById('manifest-editor').value = '{'; });
  await author.getByRole('button', { name: 'Preview selected page' }).click();
  await author.getByText('Fix the package definition before opening the setup preview.', { exact: true }).waitFor();
  assert.equal(await dialog.count(), 0);
  await authoring.close();
  console.log('Authoring: insert a variable, preview current edits and selected pages, narrow layout, Escape, focus restoration and invalid draft');

  const studio = await fixture('compiler', { colorScheme: 'light' });
  const page = await load(studio, 'compiler');
  await page.locator('#theme-json').setInputFiles(path.join(ui, 'themes', 'dracula.json'));
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'custom-json');
  assert.deepEqual(await page.evaluate(() => [
    getComputedStyle(document.documentElement).colorScheme,
    getComputedStyle(document.documentElement).getPropertyValue('--accent').trim(),
    getComputedStyle(document.querySelector('.panel')).backgroundColor,
  ]), ['dark', '#bd93f9', 'rgb(52, 55, 70)']);
  await page.locator('#theme-json').setInputFiles({
    name: 'invalid.json', mimeType: 'application/json', buffer: Buffer.from('{"theme":"invalid"}'),
  });
  await page.getByText('Invalid color token: surface', { exact: true }).waitFor({ state: 'visible' });
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'custom-json');
  await page.locator('#theme-css').setInputFiles({
    name: 'sample.css', mimeType: 'text/css', buffer: Buffer.from(':root { --theme-probe: retained; }'),
  });
  await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--theme-probe').trim() === 'retained');
  await page.reload();
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'custom-json');
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--theme-probe')), '');
  console.log('Studio: shipped Dracula JSON persists; invalid JSON does not remove it; CSS is session-only');
  await studio.close();
} finally {
  await browser.close();
}
