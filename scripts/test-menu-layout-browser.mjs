// Browser contract for application menu geometry and accessible shortcut names.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.APPWRAP_PLAYWRIGHT || 'playwright-core');
const ui = fileURLToPath(new URL('../ui/', import.meta.url));
const origin = 'https://appwrap-menu.invalid';
const types = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png' };
const browser = await chromium.launch({
  executablePath: process.env.APPWRAP_CHROMIUM || undefined, headless: true,
  args: ['--disable-background-networking', '--disable-component-update', '--no-first-run'],
});
const evidence = process.env.APPWRAP_MENU_EVIDENCE;
if (evidence) await mkdir(evidence, { recursive: true });
const cases = [
  { name: 'light', colorScheme: 'light' },
  { name: 'dark', colorScheme: 'dark' },
  { name: 'forced-colors', colorScheme: 'dark', forcedColors: 'active' },
  { name: 'large-text-rtl', colorScheme: 'dark', rtl: true },
];

try {
  for (const { name, rtl, ...media } of cases) {
    const context = await browser.newContext({ viewport: { width: 760, height: 560 }, ...media });
    await context.route('**/*', async (route) => {
      const url = new URL(route.request().url());
      if (url.origin !== origin) return route.abort();
      const file = path.resolve(ui, '.' + decodeURIComponent(url.pathname));
      const relative = path.relative(ui, file);
      if (!relative || relative.startsWith('..') || path.isAbsolute(relative)) return route.abort();
      try {
        await route.fulfill({ body: await readFile(file), contentType: types[path.extname(file)] || 'text/plain' });
      } catch { await route.abort(); }
    });
    await context.addInitScript(() => {
      window.__TAURI__ = { core: { invoke: async (command) => {
        if (command === 'app_mode') return 'compiler';
        if (command === 'system_appearance') return { accent: '#427fa2' };
        throw new Error('Not supported by the menu fixture: ' + command);
      } } };
    });
    const page = await context.newPage();
    await page.goto(origin + '/index.html');
    await page.locator('[data-mode-level="advanced"]').waitFor();
    await page.keyboard.press('Escape');
    await page.evaluate(() => {
      window.fixtureToolClicks = [];
      for (const name of ['preview', 'test', 'build']) {
        document.getElementById('toolbar-' + name).addEventListener('click', (event) => {
          event.stopImmediatePropagation();
          window.fixtureToolClicks.push(name);
        }, true);
      }
    });
    if (rtl) await page.evaluate(() => {
      document.documentElement.dir = 'rtl';
      for (const item of document.querySelectorAll('.menu-item, .menu-key')) item.style.fontSize = '18px';
    });
    const file = page.getByRole('button', { name: 'File', exact: true });
    await file.focus();
    await page.keyboard.press('ArrowDown');
    const menu = page.locator('#menu-file');
    const rows = menu.locator('[aria-keyshortcuts]');
    assert.equal(await rows.count(), 4);
    assert.deepEqual(await menu.getByRole('menuitem').allTextContents().then(labels => labels.map(s => s.replace(/Ctrl\+[\w+]+$/, ''))),
      ['New package', 'Open…', 'Save', 'Save As…', 'Exit']);
    const names = await menu.ariaSnapshot();
    assert.match(names, /menuitem "New package"/);
    assert.doesNotMatch(names, /Ctrl\+/);
    assert.deepEqual(await rows.evaluateAll(items => items.map(item => item.getAttribute('aria-keyshortcuts'))),
      ['Control+N', 'Control+O', 'Control+S', 'Control+Shift+S']);
    const geometry = await rows.evaluateAll(items => items.map(item => {
      const label = item.querySelector('.menu-label').getBoundingClientRect();
      const key = item.querySelector('.menu-key').getBoundingClientRect();
      const row = item.getBoundingClientRect();
      return { gap: document.dir === 'rtl' ? label.left - key.right : key.left - label.right,
        edge: document.dir === 'rtl' ? key.left : key.right,
        keyInside: key.left > row.left && key.right < row.right,
        labelInside: label.left > row.left && label.right < row.right };
    }));
    for (const row of geometry) {
      assert.ok(row.gap >= 15, name + ': keep a visible gap');
      assert.ok(row.keyInside && row.labelInside, name + ': no clipped text');
      assert.equal(row.edge, geometry[0].edge, name + ': shortcuts use one column');
    }
    if (evidence) await menu.screenshot({ path: path.join(evidence, name + '.png') });
    await page.keyboard.press('Escape');
    assert.equal(await menu.isVisible(), false);
    assert.equal(await file.evaluate(node => document.activeElement === node), true);
    for (const id of ['edit', 'view', 'project', 'build', 'validate', 'help']) {
      await page.locator('#menu-' + id + '-button').click();
      const box = await page.locator('#menu-' + id).boundingBox();
      assert.ok(box && box.x >= 0 && box.x + box.width <= 760, name + ': ' + id + ' fits viewport');
      await page.keyboard.press('Escape');
    }
    for (const [group, label, code] of [['project','Preview installer screens','F8'],
      ['validate','Test install plan (dry run)','F6'], ['build','Build selected output','F7']]) {
      await page.locator('#menu-' + group + '-button').click();
      assert.deepEqual(await page.locator('#menu-' + group + ' [aria-keyshortcuts]').evaluateAll(items =>
        items.map(item => [item.querySelector('.menu-label').textContent, item.getAttribute('aria-keyshortcuts')])),
        [[label,code]]);
      await page.keyboard.press('Escape');
    }
    await page.locator('#menu-project-button').click();
    await page.locator('#menu-preview').click();
    await page.keyboard.press('F6');
    await page.keyboard.press('F7');
    await page.keyboard.press('F8');
    assert.deepEqual(await page.evaluate(() => window.fixtureToolClicks), ['preview', 'test', 'build', 'preview']);
    await page.evaluate(() => document.querySelector('#modal-root').append(document.createElement('div')));
    await page.keyboard.press('F7');
    assert.equal(await page.evaluate(() => window.fixtureToolClicks.length), 4, 'active modal must block Build shortcut');
    console.log(name + ': shortcuts aligned and readable; menus fit; Escape restores focus');
    await context.close();
  }
} finally {
  await browser.close();
}
