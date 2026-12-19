// Offline browser contract for the Welcome flow and shared Studio editor.
// The native compiler and filesystem are not invoked.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.APPWRAP_PLAYWRIGHT || 'playwright-core');
const ui = fileURLToPath(new URL('../ui/', import.meta.url));
const origin = 'https://appwrap-studio.test';
const types = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript',
  '.toml': 'text/plain', '.json': 'application/json', '.png': 'image/png' };
const evidence = process.env.APPWRAP_STUDIO_EVIDENCE;
if (evidence) await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  executablePath: process.env.APPWRAP_CHROMIUM || undefined,
  headless: true,
  args: ['--disable-background-networking', '--disable-component-update', '--no-first-run'],
});

const sample = {
  schema_version: 1,
  package: { id: 'fixture', name: 'FieldNotes', version: '1.0.0', publisher: 'Test', description: 'Synthetic Studio fixture.', main_executable: 'App.exe' },
  install: { default_scope: 'per_user', default_dir: '{localappdata}\\Programs\\{app.id}', architectures: ['x64'], shortcuts: [] },
  components: [{ id: 'core', name: 'Application', required: true, default: true }],
  files: [{ source: 'App.exe', destination: '{app}\\App.exe', size: 16, component: 'core' },
    { source: 'readme.txt', destination: '{app}\\docs\\readme.txt', size: 4, component: 'core' }],
  actions: [], prerequisites: [],
};
const readOnly = ['app_mode', 'system_appearance', 'validate_manifest', 'studio_environment',
  'studio_recovery_status', 'studio_project_recovery_status', 'get_window_state', 'app_version',
  'scan_source_folder', 'analyze_package', 'recommendations'];

async function fixture(options = {}, recoveryDraft = false) {
  const context = await browser.newContext({ viewport: { width: 1080, height: 720 }, colorScheme: 'dark', ...options });
  context.setDefaultTimeout(10000);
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
  await context.addInitScript(({ manifest, recoveryDraft }) => {
    const plan = { issues: [], errorCount: 0, warningCount: 0, architecture: 'x64',
      architectures: ['x64'], osVersion: '11', webview2Available: true, installScope: 'per_user',
      totalBytes: 20, networkRequired: false, files: manifest.files,
      changes: manifest.files.map(({ destination }) => ({ action: 'copy', target: destination, detail: 'Synthetic plan only' })),
      uninstallPlan: [], rollbackPlan: [], output: 'C:\\Fixture\\Setup.exe' };
    globalThis.fixtureCalls = [];
    globalThis.__TAURI__ = { core: { invoke: async (command, args) => {
      fixtureCalls.push({ command, args });
      if (command === 'validate_manifest') return args.format === 'json' ? {actions: [], prerequisites: [], security: {}, ...JSON.parse(args.manifestText)} : manifest;
      if (command === 'analyze_package') return plan;
      if (command === 'recommendations') return [];
      if (command === 'scan_source_folder') return { root: args.sourceRoot, files: [...manifest.files.filter(file => !globalThis.missingApp || file.source !== 'App.exe'), {source: 'assets\\extra.txt', size: 2}], totalBytes: 22 };
      if (command === 'studio_write_draft') return { ...args.draft, updatedAtMs: 3600 };
      if (command === 'studio_environment') return { defaultSigningKey: 'C:\\Fixture\\local.key' };
      if (command === 'studio_recovery_status' || command === 'studio_project_recovery_status') return { drafts: recoveryDraft ? [{state:'unnamed',draft:{updatedAtMs:1700000000000,projectPath:null}}] : [], unreadableDrafts: [], interruptedBuilds: [] };
      if (command === 'system_appearance') return { accent: '#b15872' };
      if (command === 'app_mode') return 'compiler';
      if (command === 'app_version') return 'fixture';
      if (command === 'choose_save_file') return globalThis.nextSetupOutput ?? null;
      if (command === 'create_signing_key' && globalThis.quickFixture) return {created:true, path: args.path};
      if (command === 'compile_package' && globalThis.quickFixture) return {output:args.request.output, bytes:1024, sha256:'a'.repeat(64), elapsed_ms:1};
      if (command === 'save_build_receipt' && globalThis.quickFixture) return args.output + '.receipt.json';
      if (command === 'get_window_state') return { maximized: false };
      throw new Error('Unexpected native action in fixture: ' + command);
    }}};
  }, { manifest: sample, recoveryDraft });
  return context;
}

try {
  const context = await fixture();
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.goto(origin + '/index.html');
  const welcome = page.getByRole('dialog', { name: 'Setup Wizard', exact: true });
  const skip = welcome.getByRole('checkbox', { name: 'Do not open Setup Wizard at startup' });
  await welcome.waitFor();
  assert.deepEqual(await welcome.locator('.first-run-footer button').allTextContents(), ['Open Advanced','Next']);
  assert.equal(await page.locator('#files-step').evaluate(el => !!el.closest('#compiler-view')), true, 'real editor remains behind Welcome');
  assert.equal(await page.locator('body').getAttribute('data-mode-level'), 'advanced');
  if (evidence) await page.screenshot({ path: path.join(evidence, 'welcome.png') });
  await welcome.getByRole('button', { name: 'Close Setup Wizard' }).click();
  await welcome.waitFor({ state: 'hidden' });
  await page.locator('#studio-section-header').waitFor();
  assert.equal(await page.locator('body').getAttribute('aria-current'), null);
  const rail = page.getByRole('navigation', { name: 'Advanced sections' });
  assert.deepEqual(await rail.getByRole('button').evaluateAll(nodes => nodes.map(n => n.getAttribute('aria-label'))),
    ['Files', 'Wizard Texts', 'Window', 'Options', 'Uninstaller', 'PortableApps.com', 'Build']);
  assert.equal(await rail.locator('.studio-rail-tooltip:visible').count(), 0);
  await rail.getByRole('button', { name: 'Wizard Texts' }).hover();
  await rail.getByText('Wizard Texts').waitFor();
  assert.equal(await rail.getByRole('button', { name: 'Files', exact: true }).getAttribute('aria-current'), 'page');

  const mode = () => page.locator('body').getAttribute('data-mode-level');
  const view = async label => {
    await page.getByRole('button', { name: 'View', exact: true }).click();
    await page.getByRole('menuitemradio', { name: label }).click();
  };
  const fullSetup = async () => {
    if (await welcome.isVisible()) await welcome.getByRole('button', {name:'Open Advanced'}).click();
    await page.getByRole('button', {name:'View',exact:true}).click();
    await page.getByRole('menuitem', {name:'Full Setup Wizard…',exact:true}).click();
    await welcome.locator('#setup-wizard-stage-title').waitFor();
  };
  const select = name => rail.getByRole('button', { name, exact: true }).click();
  const advancedHeading = () => page.locator('#studio-section-title');
  await select('Options');
  await page.getByRole('button', { name: 'Project Definition' }).click();
  await page.locator('#package-step').waitFor();
  await page.evaluate((manifest) => {
    document.querySelector('#manifest-format').value = 'json';
    manifest.install.default_dir = '{programdata}\\Fixture\\{app.id}';
    manifest.install.default_scope = 'per_machine';
    document.querySelector('#manifest-editor').value = JSON.stringify(manifest, null, 2);
    document.querySelector('#manifest-editor').dispatchEvent(new Event('input', {bubbles:true}));
    document.querySelector('#source-root').value = 'C:\\Fixture\\Payload';
    document.querySelector('#output-path').value = 'C:\\Fixture\\Setup.exe';
    document.querySelector('#signing-key').value = 'C:\\Fixture\\local.key';
  }, sample);
  const geometry = (selectors) => page.evaluate(items => items.map(selector => {
    const node = document.querySelector(selector);
    const { x, y, width, height } = node.getBoundingClientRect();
    return [x, y, width, height, node.scrollTop];
  }), selectors);
  for (const width of [1360, 920]) {
    await page.setViewportSize({width,height:900});
    let frame;
    for (const section of ['Files','Wizard Texts','Window','Options','Uninstaller','Build']) {
      await select(section);
      const current = await page.locator('#compiler-view .tab-page:visible').evaluate(el => {
        const child = el.firstElementChild;
        const bounds = el.getBoundingClientRect();
        return [bounds.x,bounds.y,bounds.width,el.clientWidth,el.scrollWidth,child.getBoundingClientRect().x];
      });
      frame ??= current.slice(0,4);
      assert.deepEqual(current.slice(0,4),frame,section + ' uses the same editor frame');
      assert.ok(current[4] <= current[3] + 1,section + ' does not overflow horizontally');
    }
    await select('Wizard Texts');
    const license = await page.locator('#license-require').boundingBox();
    const label = await page.locator('label:has(#license-require)').boundingBox();
    assert.ok(license.x - label.x < 8, 'checkbox is beside its text');
  }
  await page.setViewportSize({width:1080,height:720});
  await select('Options');
  await page.getByRole('button', { name: 'Project Definition' }).click();
  const advancedGeometry = ['.app-shell', '#main-content', '.statusbar'];
  const validationBefore = await geometry(advancedGeometry);
  await page.locator('#validate-button').click();
  await page.locator('#toast').filter({ hasText: 'Manifest validated.' }).waitFor();
  assert.deepEqual(await geometry(advancedGeometry), validationBefore, 'Validate does not move Studio or its status bar');
  await select('Files');
  await page.locator('#source-root').dispatchEvent('change');
  await page.locator('#source-tree .tree-file').first().waitFor();
  assert.equal(await page.locator('#file-overrides').isVisible(), false, 'no file controls before a deliberate selection');
  const nested = page.getByRole('treeitem', { name: /extra\.txt/ });
  await nested.waitFor();
  await page.locator('#include-subfolders').uncheck();
  await nested.waitFor({ state: 'detached' });
  await page.locator('#include-subfolders').check();
  await nested.click();
  assert.equal(await page.locator('#file-overrides').isVisible(), false, 'unlisted file has no overrides until included');
  await page.locator('#include-selected-file').click();
  await page.locator('#file-overrides').waitFor();
  assert.equal(await page.locator('#include-selected-file').isVisible(), false, 'Include is not shown again for an included file');
  const included = await page.locator('#manifest-editor').inputValue();
  assert.equal(JSON.parse(included).files.length, 3, 'adding one file preserves both previously declared files');
  await page.waitForFunction(() => fixtureCalls.some(item => item.command === 'studio_write_draft'));
  const priorDraftWrites = await page.evaluate(() => fixtureCalls.filter(item => item.command === 'studio_write_draft').length);
  const selectedFile = page.getByRole('treeitem', { name: /readme\.txt/ });
  await selectedFile.click();
  await page.locator('#file-custom-options').waitFor();
  if (evidence) await page.screenshot({ path: path.join(evidence, 'advanced-files.png') });
  await page.evaluate(() => { globalThis.missingApp = true; });
  await page.locator('#source-root').dispatchEvent('change');
  await page.locator('#source-missing-note').filter({hasText:'App.exe'}).waitFor();
  assert.equal(await page.locator('#manifest-editor').inputValue(), included, 'missing file notice does not remove package entries');
  await page.evaluate(() => { globalThis.missingApp = false; });
  await page.locator('#source-root').dispatchEvent('change');
  await page.locator('#source-missing-note').waitFor({state:'hidden'});

  await select('Wizard Texts');
  assert.equal(await page.locator('#preview-location').textContent(),'{programdata}\\Fixture\\fixture');
  assert.match(await page.locator('#preview-location-label').textContent(),/All Users/);
  await page.locator('#wizard-pages').selectOption('location');
  await page.locator('#toolbar-preview').click();
  assert.equal(await page.getByLabel('Destination folder').inputValue(),'{programdata}\\Fixture\\fixture');
  await page.keyboard.press('Escape');
  await page.locator('#journey-screen').waitFor({ state: 'detached' });
  await page.locator('#wizard-pages').selectOption('license');
  await page.locator('#toolbar-preview').click();
  await page.getByText('No license file is set. The installer skips this screen.').waitFor();
  await page.keyboard.press('Escape');
  await page.locator('#journey-screen').waitFor({ state: 'detached' });

  const getInput = () => page.evaluate(() => ({
    manifest: JSON.parse(document.querySelector('#manifest-editor').value),
    key: document.querySelector('#signing-key').value,
    output: document.querySelector('#output-path').value,
    scope: document.querySelector('#install-as-admin').checked,
  }));
  const before = await getInput();
  await page.locator('#toolbar-test').click();
  await page.getByText('No scripts, registry keys, services, or firewall rules were executed.', { exact: true }).waitFor();
  const analysisCalls = () => page.evaluate(() => fixtureCalls.filter(item => item.command === 'analyze_package').map(item => item.args.request));
  const analysisBefore = (await analysisCalls()).at(-1);
  assert.equal(analysisBefore.signingKey, 'C:\\Fixture\\local.key');
  assert.equal(JSON.parse(analysisBefore.manifestText).files[1].destination, '{app}\\docs\\readme.txt');

  await page.getByRole('button', { name: 'Wizard…' }).click();
  await fullSetup();
  assert.equal(await mode(), 'basic');
  assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(), 'Project');
  await welcome.getByRole('button', { name: 'Next', exact: true }).click();
  const source = welcome.locator('#source-root');
  await source.waitFor();
  assert.ok(await welcome.evaluate(node => node.matches(':modal')));
  await page.locator('#studio-rail').waitFor({ state: 'visible' });
  assert.ok(await source.evaluate(node => !!node.closest('#setup-wizard')));
  assert.equal(await welcome.locator('#file-options-heading').isVisible(), false, 'guided source step does not show the advanced inspector');
  for (const title of ['Shortcuts', 'Registry/Config', 'Uninstall', 'Installer Options', 'PortableApps', 'Build']) {
    await welcome.getByRole('button', { name: 'Next', exact: true }).click();
    assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(), title);
    if (title === 'Registry/Config') {
      await welcome.getByText('None declared', {exact:true}).first().waitFor();
      await welcome.getByRole('button', {name:'Edit Package Definition'}).click();
      await page.getByRole('dialog', {name:'Edit Package Configuration'}).getByRole('button',{name:'Cancel'}).click();
    }
    if (title === 'Installer Options') {
      await welcome.getByRole('button', {name:'Appearance',exact:true}).click();
      assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(),'Appearance');
      await welcome.getByRole('button', { name: 'Preview Setup' }).click();
      await page.getByRole('dialog', { name: 'Setup preview' }).waitFor();
      await page.keyboard.press('Escape');
      await page.getByRole('dialog', { name: 'Setup preview' }).waitFor({state:'hidden'});
      assert.ok(await welcome.isVisible(), 'Escape closes the nested preview before Setup Wizard');
      await welcome.getByRole('button', {name:'Back',exact:true}).click();
      await welcome.getByRole('button', {name:'Wizard Texts',exact:true}).click();
      assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(),'Wizard Texts');
      await welcome.getByRole('button', {name:'Next',exact:true}).click();
      assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(),'Installer Options');
    }
  }
  const review = welcome.getByRole('button', { name: 'Review in Advanced', exact: true });
  await review.waitFor();
  await welcome.getByRole('button', { name: 'Build Now', exact: true }).waitFor();
  assert.equal(await review.evaluate(node => node === document.activeElement), true);
  assert.equal(await welcome.locator('#start-build').isVisible(), false, 'only the explicit Build Now option is offered on Finish');
  await welcome.getByRole('button', { name: 'Back', exact: true }).click();
  assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(), 'PortableApps');
  await welcome.getByRole('button', { name: 'Next', exact: true }).click();
  assert.equal(await review.evaluate(node => node === document.activeElement), true);
  await page.keyboard.press('Enter');
  await welcome.waitFor({ state: 'hidden' });
  assert.equal(await mode(), 'advanced');
  assert.equal(await advancedHeading().textContent(), 'Build');
  assert.deepEqual(await getInput(), before, 'handoff preserves the same project, output and key');
  await view('Expert pipeline');
  assert.equal(await mode(), 'expert');
  await page.locator('#ide-view').waitFor();
  await view('Advanced editor');
  assert.equal(await mode(), 'advanced');
  assert.deepEqual(await getInput(), before);
  assert.equal(await page.locator('#source-root').count(), 1);
  assert.equal(await page.locator('#signing-key').count(), 1);
  await select('Build');
  const previousAnalyses = (await analysisCalls()).length;
  await page.locator('#refresh-review').click();
  await page.waitForFunction(count => fixtureCalls.filter(item => item.command === 'analyze_package').length > count, previousAnalyses);
  assert.deepEqual((await analysisCalls()).at(-1), analysisBefore);
  await page.locator('#toolbar-test').click();
  await page.locator('#sandbox-results .check-list').waitFor();

  await page.setViewportSize({ width: 760, height: 560 });
  await page.evaluate(() => { document.documentElement.style.zoom = '125%'; });
  await rail.getByRole('button', { name: 'Files', exact: true }).focus();
  await page.keyboard.press('ArrowDown');
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-label')), 'Wizard Texts');
  await page.keyboard.press('Enter');
  assert.equal(await advancedHeading().textContent(), 'Wizard Texts');
  const bounds = await rail.getByRole('button', { name: 'Build', exact: true }).boundingBox();
  assert.ok(bounds && bounds.y + bounds.height <= 560, 'All seven rail buttons must fit at minimum size and 125% zoom');
  if (evidence) await page.screenshot({ path: path.join(evidence, 'compact-125.png') });
  const calls = await page.evaluate(() => [...new Set(fixtureCalls.map(item => item.command))]);
  assert.equal(await page.evaluate(() => fixtureCalls.filter(item => item.command === 'studio_write_draft').length), priorDraftWrites, 'wizard navigation and handoff did not cause another save');
  assert.deepEqual(calls.filter(command => command !== 'studio_write_draft' && !readOnly.includes(command)), []);
  assert.deepEqual(errors, []);

  await page.reload();
  await welcome.waitFor();
  assert.equal(await skip.isChecked(), false);
  const next = welcome.getByRole('button', { name: 'Next', exact: true });
  await next.click();
  await welcome.locator('#source-root').waitFor();
  const nextBounds = await next.boundingBox();
  assert.ok(nextBounds && nextBounds.y + nextBounds.height <= 560, 'Next remains visible at the minimum viewport');
  if (evidence) await page.screenshot({ path: path.join(evidence, 'wizard-compact.png') });
  await page.keyboard.press('Escape');
  await welcome.waitFor({ state: 'hidden' });
  await page.locator('#toolbar-wizard').click();
  await skip.check();
  assert.equal(await page.evaluate(() => localStorage.getItem('appwrap.skipSetupWizardOnLaunch')), 'true');
  await welcome.getByRole('button', { name: 'Open Advanced' }).click();
  await page.reload();
  await rail.waitFor();
  assert.equal(await welcome.count(), 0);
  await page.locator('#toolbar-wizard').click();
  await skip.uncheck();
  await page.keyboard.press('Escape');
  await welcome.waitFor({ state: 'hidden' });
  assert.equal(await mode(), 'advanced');
  await page.reload();
  await welcome.waitFor();
  assert.equal(await skip.isChecked(), false);
  // A clean launch begins with the bundled example. A real source folder
  // replaces only that untouched example through an explicit starter review.
  await fullSetup();
  await welcome.locator('#package-name').fill('New App');
  await welcome.locator('#package-publisher').fill('Fixture');
  await welcome.locator('#package-version').fill('2.1.0');
  await welcome.locator('#package-description').fill('A desktop layout fixture.');
  await welcome.getByRole('button', { name: 'Next', exact: true }).click();
  await welcome.locator('#source-root').fill('C:\\Fixture\\NewSource');
  await welcome.locator('#source-root').dispatchEvent('change');
  await welcome.locator('#source-tree .tree-file').first().waitFor();
  await welcome.getByRole('button', { name: 'Next', exact: true }).click();
  const folder = page.getByRole('dialog', { name: 'Start from a folder' });
  await folder.waitFor();
  assert.equal(await folder.locator('#folder-starter-name').inputValue(), 'New App');
  assert.equal(await folder.locator('#folder-starter-publisher').inputValue(), 'Fixture');
  await folder.getByRole('button', { name: 'Create editable project' }).click();
  await folder.waitFor({ state: 'hidden' });
  assert.equal(await welcome.locator('#setup-wizard-stage-title').textContent(), 'Shortcuts');
  const newManifest = JSON.parse(await page.locator('#manifest-editor').inputValue());
  assert.equal(newManifest.package.name, 'New App');
  assert.equal(newManifest.package.version, '2.1.0');
  assert.equal(newManifest.package.description, 'A desktop layout fixture.');
  assert.deepEqual(newManifest.files.map(item => item.source), ['App.exe', 'readme.txt', 'assets\\extra.txt']);
  await page.setViewportSize({ width: 1360, height: 900 });
  await page.evaluate(() => { document.documentElement.style.zoom = ''; });
  const pageOverflows = [];
  const noPageScroll = async title => {
    const size = await welcome.locator('#setup-wizard-pages').evaluate(node => [node.clientHeight, node.scrollHeight]);
    if (size[1] > size[0] + 2) pageOverflows.push(title + ': ' + size.join('/'));
  };
  await noPageScroll('Shortcuts');
  for (const title of ['Registry/Config', 'Uninstall', 'Installer Options', 'PortableApps']) {
    await welcome.getByRole('button', { name: 'Next', exact: true }).click();
    await welcome.getByRole('heading', {name: title, exact: true}).first().waitFor();
    await noPageScroll(title);
    if (title === 'Registry/Config') {
      await welcome.getByRole('button', {name:'Edit Package Definition'}).click();
      const configuration = page.getByRole('dialog', {name:'Edit Package Configuration'});
      const updated = {...newManifest,registry:[{id:'sample-setting',hive:'hkcu',path:'Software\\Fixture',name:'Sample',value:{type:'string',data:'example'}}]};
      const configEditor = configuration.locator('#registry-config-source');
      await configEditor.fill('{not valid JSON');
      await configuration.getByRole('button', {name:'Validate and Apply'}).click();
      await configuration.locator('#registry-config-error').filter({hasText:/JSON|position/}).waitFor();
      assert.deepEqual(JSON.parse(await page.locator('#manifest-editor').inputValue()), newManifest);
      await configEditor.fill(JSON.stringify(updated));
      await configuration.getByRole('button', {name:'Validate and Apply'}).click();
      await configuration.waitFor({state:'hidden'});
      await welcome.locator('#registry-config-summary').getByText(/1 declared.*Fixture/).waitFor();
      const retained = JSON.parse(await page.locator('#manifest-editor').inputValue());
      assert.deepEqual(retained.registry, updated.registry);
      assert.deepEqual(retained.files, newManifest.files);
    }
  }
  const choose = welcome.getByRole('button', {name: 'Choose Setup output', exact: true});
  const pathInput = page.locator('#output-path');
  await choose.click();
  await page.waitForFunction(() => fixtureCalls.some(item => item.command === 'choose_save_file'));
  assert.equal(await pathInput.inputValue(), '');
  await page.evaluate(() => { globalThis.nextSetupOutput = 'C:\\Fixture\\MyQaSetup.exe'; });
  await choose.click();
  await page.waitForFunction(() => document.querySelector('#output-path').value.endsWith('MyQaSetup.exe'));
  assert.equal(await choose.innerText(), 'MyQaSetup.exe');
  assert.equal(await page.locator('#overwrite-output').isChecked(), false);
  assert.deepEqual(pageOverflows, [], 'Standard Setup pages should not scroll at 1360×900');
  await page.keyboard.press('Escape');
  await welcome.waitFor({state: 'hidden'});
  await page.locator('#toolbar-wizard').click();
  const introWidth = (await welcome.boundingBox()).width;
  await welcome.getByRole('button', { name: 'Next', exact: true }).click();
  const guidedWidth = (await welcome.boundingBox()).width;
  assert.ok(introWidth <= 710 && guidedWidth > introWidth + 200, 'Welcome is compact and the guided pages expand');
  await welcome.locator('#source-tree .tree-file').first().waitFor();
  const wizardGeometry = ['#setup-wizard', '#setup-wizard-pages', '.wizard-footer', '.statusbar'];
  const filesBefore = await geometry(wizardGeometry);
  await welcome.locator('#include-files').click();
  await page.locator('#toast').filter({hasText: 'Included listed files.'}).waitFor();
  assert.deepEqual(await geometry(wizardGeometry), filesBefore, 'Include Listed Files does not move the wizard or its controls');
  await page.locator('#toast').waitFor({state: 'hidden'});
  assert.deepEqual(await geometry(wizardGeometry), filesBefore, 'Toast expiry does not move the wizard');
  await context.close();
  const recoveryContext = await fixture({viewport:{width:1100,height:780}}, true);
  const rp = await recoveryContext.newPage();
  await rp.goto(origin + '/index.html');
  const recovery = rp.getByRole('alertdialog',{name:'Recover unsaved work'});
  await recovery.waitFor();
  assert.equal(await rp.locator('#setup-wizard').isVisible(),false,'recovery does not stack over Welcome');
  const buttons = await recovery.getByRole('button').evaluateAll(nodes=>nodes.map(node=>node.getBoundingClientRect().top));
  assert.ok(buttons.every(top=>top===buttons[0]), 'recovery actions fit in one row on desktop');
  await recovery.getByRole('button',{name:'Not now'}).click();
  await recovery.waitFor({state:'hidden'});
  await rp.locator('#toolbar-wizard').click();
  await rp.getByRole('dialog',{name:'Setup Wizard',exact:true}).waitFor();
  await recoveryContext.close();
  const quick = await fixture({viewport:{width:1360,height:900}});
  const qp = await quick.newPage();
  await qp.goto(origin + '/index.html');
  const qw = qp.locator('#setup-wizard');
  await qw.waitFor();
  const nextQ = () => qw.getByRole('button', {name:'Next', exact:true}).click();
  await qp.evaluate(() => {globalThis.quickFixture = true;});
  await nextQ();
  assert.equal(await qw.locator('#setup-wizard-stage-title').textContent(), 'Choose Files');
  await nextQ();
  await qp.locator('#toast').filter({hasText:'Choose and scan'}).waitFor();
  await qw.locator('#source-root').fill('C:\\Fixture\\NewSource');
  await qw.locator('#source-root').dispatchEvent('change');
  await qw.locator('#source-tree .tree-file').first().waitFor();
  assert.equal(await qw.locator('#include-files').isVisible(), false);
  assert.match(await qw.locator('#source-summary').textContent(), /will be included/);
  await nextQ();
  await qw.getByRole('heading',{name:'Name Your App',exact:true}).waitFor();
  await qw.locator('#quick-name').fill('Everyday App');
  await nextQ();
  assert.equal(await qw.locator('#quick-details-error').textContent(), 'Enter your name or organization.');
  await qw.locator('#quick-publisher').fill('Fixture');
  await qw.locator('#quick-description').fill('A simple installer.');
  await qw.getByRole('button',{name:'Back',exact:true}).click();
  await nextQ();
  assert.equal(await qw.locator('#quick-publisher').inputValue(), 'Fixture');
  await nextQ();
  await qw.getByRole('heading',{name:'Review and Build',exact:true}).waitFor();
  assert.match(await qw.locator('#wizard-position').textContent(), /3 of 3/);
  const buildQ = qw.locator('#wizard-build');
  assert.equal(await buildQ.isEnabled(), false);
  assert.equal(await qw.locator('#output-mode-paf').isVisible(), false);
  assert.equal(await qp.evaluate(() => fixtureCalls.filter(call => call.command === 'compile_package').length), 0);
  await qp.evaluate(() => {globalThis.nextSetupOutput = 'C:\\Fixture\\Everyday-Setup.exe';});
  await qw.locator('#quick-choose-output').click();
  await qw.locator('#quick-review-output').filter({hasText: 'Everyday-Setup.exe'}).waitFor();
  assert.equal(await buildQ.isEnabled(), false);
  await qw.locator('#quick-create-key').click();
  await qw.getByText('Ready to build.',{exact:true}).waitFor();
  assert.equal(await buildQ.isEnabled(), true);
  assert.equal(await qp.evaluate(() => fixtureCalls.filter(call => call.command === 'compile_package').length), 0);
  await buildQ.click();
  await qp.waitForFunction(() => fixtureCalls.some(call => call.command === 'compile_package'));
  const requestQ = await qp.evaluate(() => fixtureCalls.find(call => call.command === 'compile_package').args.request);
  const manifestQ = JSON.parse(requestQ.manifestText);
  assert.equal(manifestQ.package.name, 'Everyday App');
  assert.equal(manifestQ.install.default_scope, 'per_user');
  assert.equal(manifestQ.update.enabled, false);
  assert.deepEqual(manifestQ.files.map(file => file.source), ['App.exe','readme.txt','assets\\extra.txt']);
  assert.equal(requestQ.output, 'C:\\Fixture\\Everyday-Setup.exe');
  assert.equal(requestQ.overwrite, false);
  await qp.getByRole('heading',{name:'Installer built successfully',exact:true}).waitFor();
  await quick.close();
  console.log('PASS: Wizard on each launch, opt-out and opt-in persistence, same modal through Next/Back, focus, seven Advanced icons, unchanged project and review inputs, read-only preview/test, compact layout.');
} finally {
  await browser.close();
}
