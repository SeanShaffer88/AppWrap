// Offline browser contract for authoring and checking a prepared PortableApps package.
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
const evidence = undefined;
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
      if (command === 'portable_inspect') return { appInfoIni:'[Details]\\nName=Source Fixture', appId:'SourcePortable',
        name:'Source Fixture', launcherIni:'[Launch]\\nProgramExecutable=Old.exe\\n[FilesMove]\\nexample.ini=%PAL:AppDir%\\n[Activate]\\nRegistry=true', displayVersion:'1.0.0', launcherExe:'SourcePortable.exe', splashTime:1500, dataDirectory:'Data', registryMode:'disabled',
        license:{freeware:true} };
      if (command === 'portable_format_validate') {
        if (globalThis.delayFormat) await new Promise(resolve => { globalThis.finishFormat = resolve; });
        const valid = args.request.metadata.name !== 'Broken';
        return { valid, diagnostics:valid ? [] : [{field:'metadata.name',message:'Name rejected'}],
          appInfoIni:'[Details]\\nName=' + args.request.metadata.name };
      }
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
  const context = await fixture({viewport:{width:940,height:680}});
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(origin + '/index.html');
  await page.getByRole('button',{name:'Open Advanced',exact:true}).click();
  const rail = page.getByRole('navigation',{name:'Advanced sections'});
  await rail.getByRole('button',{name:'PortableApps.com',exact:true}).click();
  await page.getByRole('heading',{name:'PortableApps.com',exact:true}).waitFor();
  await page.locator('#paf-folder').fill('C:\\Fixture\\Prepared Package');
  await page.getByRole('button',{name:'Read Source Settings',exact:true}).click();
  await page.locator('#paf-properties').getByText('SourcePortable.exe',{exact:true}).waitFor();
  assert.equal(await page.locator('#paf-name').inputValue(),'','reading the source does not overwrite edits');
  assert.equal(await page.locator('#paf-name').getAttribute('placeholder'),'Source Fixture');
  await page.getByRole('button',{name:'Use Source ID and Version',exact:true}).click();
  assert.equal(await page.locator('#paf-app-id').inputValue(),'SourcePortable');
  assert.equal(await page.locator('#paf-version').inputValue(),'1.0.0');
  await page.locator('summary').filter({hasText:'Artwork, Launcher and Installer Settings'}).click();
  await page.getByRole('button',{name:'Use Source Launcher Settings',exact:true}).click();
  await page.locator('#paf-pal-program').fill('New.exe');
  await page.locator('#paf-pal-registry').selectOption('false');
  await page.locator('#paf-pal-splash').fill('320');
  await page.getByRole('button',{name:'Apply to Draft',exact:true}).click();
  const launcher = await page.locator('#paf-launcher-ini').inputValue();
  assert.match(launcher,/ProgramExecutable=New.exe/);
  assert.match(launcher,/SplashTime=320/);
  assert.match(launcher,/Registry=false/);
  assert.match(launcher,/example.ini=%PAL:AppDir%/);
  await page.locator('#paf-app-id').fill('FixturePortable');
  await page.locator('#paf-name').fill('Broken');
  await page.locator('#paf-version').fill('1.2.3');
  await page.locator('#paf-license-opensource').selectOption('yes');
  const validate = page.getByRole('button',{name:'Validate PortableApps Format',exact:true});
  await validate.click();
  await page.locator('#paf-validation-issues').getByText(/Name rejected/).waitFor();
  await page.evaluate(() => { globalThis.delayFormat = true; });
  await validate.click();
  await page.waitForFunction(() => typeof globalThis.finishFormat === 'function');
  await page.locator('#paf-name').fill('Saved for USB');
  await page.evaluate(() => { globalThis.delayFormat = false; globalThis.finishFormat(); });
  assert.equal(await page.locator('#paf-validation-issues li').count(),0,'stale error is not shown');
  await page.getByRole('button',{name:'Validate',exact:true}).first().click();
  await page.getByRole('menuitem',{name:'Validate PortableApps Format',exact:true}).click();
  await page.locator('#paf-readiness-status').filter({hasText:/Format and path checks passed/}).waitFor();
  const request = await page.evaluate(() => fixtureCalls.filter(c => c.command === 'portable_format_validate').at(-1).args.request);
  assert.equal(request.appId,'FixturePortable');
  assert.equal(request.version,'1.2.3');
  assert.equal(request.output,'');
  assert.equal(request.installerToolchain,null);
  assert.deepEqual(request.metadata.license,{openSource:true});
  assert.equal(request.metadata.name,'Saved for USB');
  assert.match(await page.locator('#paf-appinfo-preview').textContent(),/Saved for USB/);
  assert.equal(await page.evaluate(() => fixtureCalls.some(c => /^build_|^compile_/.test(c.command))),false);
  assert.equal(await page.locator('#output-mode-setup').getAttribute('aria-pressed'),'true','format validation does not switch output');
  assert.deepEqual(errors,[]);
  await context.close();
  console.log('PortableApps Studio: dedicated page, source read, metadata, read-only validation, stale edit guard, and selected-output preservation passed.');
} finally { await browser.close(); }
