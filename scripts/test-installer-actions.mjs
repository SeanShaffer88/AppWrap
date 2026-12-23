import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const ribbonSource = readFileSync(new URL('../ui/ribbon-progress.js', import.meta.url), 'utf8');
const source = readFileSync(new URL('../ui/app.js', import.meta.url), 'utf8');
const installer = source.slice(0, source.lastIndexOf('\ninitWindowChrome();'));
assert.ok(installer.length > 0 && installer.length < source.length);
const stages = ['welcome', 'license', 'components', 'path', 'ready', 'progress', 'finish'];

class Control {
  constructor(props) { Object.assign(this, props); }
  addEventListener(event, callback) { this[event] = callback; }
  setAttribute() {}
  removeAttribute() {}
  classList = {
    values: new Set(),
    remove(...classes) { for (const name of classes) this.values.delete(name); },
    toggle(name, force = !this.values.has(name)) {
      if (force) this.values.add(name);
      else this.values.delete(name);
      return force;
    },
  };
}

function fixture({ installError, publisherKeyError, pendingInstall } = {}) {
  const calls = [];
  const startupCalls = [];
  const nodes = new Map();
  const transient = ['install-directory', 'launch-after', 'verbose-install', 'installer-publisher-key', 'check-publisher-key', 'publisher-key-result'];
  const stepHeaders = stages.map((step) => new Control({ dataset: { step } }));
  let buttons = [];
  let scopes = [];
  let approved = [];
  const index = new Control({
    querySelector: (selector) => stepHeaders.find((node) => selector.includes('"' + node.dataset.step + '"')),
    querySelectorAll: () => stepHeaders,
  });
  nodes.set('progress-stage', new Control({}));
  nodes.set('progress-percent', new Control({}));
  nodes.set('progress-detail', new Control({}));
  nodes.set('step-list', index);
  nodes.set('installer-step', new Control({ querySelectorAll: (selector) => selector === '[data-action]' ? buttons : [] }));
  for (const id of ['compiler-view', 'installer-view', 'installer-name', 'installer-version', 'installer-title', 'trust-card', 'installer-icon', 'installer-banner', 'health-dashboard', 'installer-log', 'log-output', 'compiler-status']) {
    nodes.set(id, new Control({ style: {} }));
  }

  const context = vm.createContext({
    document: {
      body: { dataset: {} },
      documentElement: { dataset: {}, style: { setProperty() {}, removeProperty() {} } },
      getElementById: (id) => nodes.get(id) ?? null,
      querySelectorAll: (selector) => selector === 'input[name="scope"]' ? scopes
        : selector === '[data-approve-action]:checked' ? approved : [],
    },
    window: {},
    setTimeout, clearTimeout,
    requestAnimationFrame: callback => setImmediate(callback),
    cancelAnimationFrame: clearImmediate,
    __TAURI__: { core: { invoke: async (command,args) => {
      if (command === 'system_appearance') return {};
      if (command === 'prepare_startup_window' || command === 'reveal_startup_window') {
        startupCalls.push([command, JSON.parse(JSON.stringify(args))]);
        return {};
      }
      calls.push([command, JSON.parse(JSON.stringify(args))]);
      if (command === 'start_install' && installError) throw new Error(installError);
      if (command === 'start_install' && pendingInstall) return pendingInstall;
      if (command === 'verify_publisher_key' && publisherKeyError) throw new Error(publisherKeyError);
      return { success: true, installedFiles: args.request?.simulate ? 0 : 1 };
    } } },
    draw: (step, request, verbose) => {
      for (const id of transient) nodes.delete(id);
      scopes = [];
      approved = [];
      if (step === 'welcome') {
        nodes.set('installer-publisher-key', new Control({ value: '' }));
        nodes.set('check-publisher-key', new Control({ disabled: false }));
        nodes.set('publisher-key-result', new Control({ textContent: '' }));
      }
      if (step === 'path') {
        nodes.set('install-directory', new Control({ value: request.directory }));
        nodes.set('launch-after', new Control({ checked: request.launchAfterInstall }));
        scopes = ['per_user','per_machine'].map((value) => new Control({ value }));
      }
      if (step === 'ready') nodes.set('verbose-install', new Control({ checked: verbose }));
      buttons = ({ welcome: ['next','simulate','cancel'], components: ['next'], path: ['next'], ready: ['back','install'], finish: ['finish'] }[step] ?? [])
        .map((action) => new Control({ dataset: { action } }));
    },
  });
  vm.runInContext(ribbonSource, context);
  vm.runInContext(installer + '\nrenderStep = () => { draw(state.step, state.request, state.verbose); wireStep(); };', context);
  const show = async (install = {}) => {
    context.input = {
      manifest: { package: { id: 'demo', name: 'Demo', version: '1.0.0' }, install, components: [{ id: 'core', required: true }], files: [] },
      branding: { icon: { mime: 'image/png', dataBase64: '' }, banner: { mime: 'image/png', dataBase64: '' } },
    };
    await vm.runInContext('showInstaller(input)', context);
    assert.deepEqual(startupCalls, [
      ['prepare_startup_window', { route: 'welcome' }],
      ['reveal_startup_window', { route: 'welcome' }],
    ], 'welcome must be prepared before being presented');
  };
  const click = (action) => buttons.find((button) => button.dataset.action === action).click();
  return {
    show, click, calls, nodes,
    dispatch: (event) => { context.progressEvent = event; vm.runInContext('updateHealth(progressEvent)', context); },
    view: () => vm.runInContext('({step:state.step,busy:state.busy,html:renderFinish()})', context),
    selectScope: (i) => scopes[i].change(),
    addApproval: (id) => approved.push({ dataset: { approveAction: id } }),
  };
}

async function toPath(f) {
  await f.click('next');
  await f.click('next');
}

test('welcome Simulate does not require fields only present on later steps', async () => {
  const f = fixture();
  await f.show({ launch_after_install: false });
  await f.click('simulate');
  const [[action,{request}]] = f.calls;
  assert.equal(action,'preview_install');
  assert.equal(request.simulate,true);
  assert.equal(request.installRoot,'{localappdata}\\Programs\\demo');
  assert.equal(request.launch,false);
  assert.equal(request.noLaunch,true);
  assert.deepEqual(request.approvedActions, []);
});

test('Ready Install uses reviewed path, launch choice, and approval once', async () => {
  const f = fixture();
  await f.show();
  await toPath(f);
  f.nodes.get('install-directory').value=' E:\\Sample folder ';
  f.nodes.get('launch-after').checked=false;
  await f.click('next');
  assert.equal(f.nodes.has('install-directory'),false);
  await f.click('back');
  assert.equal(f.nodes.get('install-directory').value,'E:\\Sample folder');
  assert.equal(f.nodes.get('launch-after').checked,false);
  await f.click('next');
  f.addApproval('reviewed-action');
  f.nodes.get('verbose-install').checked=true;
  await f.click('install');
  assert.equal(f.calls.length, 1);
  const [[action,{request}]] = f.calls;
  assert.equal(action,'start_install');
  assert.equal(request.installRoot,'E:\\Sample folder');
  assert.equal(request.directory,'E:\\Sample folder');
  assert.equal(request.scope,'per_user');
  assert.equal(request.launch,false);
  assert.equal(request.noLaunch,true);
  assert.equal(request.verbose,true);
  assert.equal(request.simulate,false);
  assert.deepEqual(request.approvedActions,['reviewed-action']);
});

test('scope change updates an untouched default and preserves an explicit path', async () => {
  for (const useCustom of [false,true]) {
    const f = fixture();
    await f.show();
    await toPath(f);
    if (useCustom) f.nodes.get('install-directory').value='E:\\Alternate';
    f.selectScope(1);
    await f.click('next');
    await f.click('install');
    const request=f.calls[0][1].request;
    assert.equal(request.scope,'per_machine');
    assert.equal(request.installRoot,useCustom ? 'E:\\Alternate' : 'C:\\Program Files\\demo');
  }
});
test('a failed install can be closed and does not claim rollback', async () => {
  const failure = 'The publisher <key> is not pinned.';
  const f = fixture({ installError: failure });
  await f.show();
  await toPath(f);
  await f.click('next');
  await f.click('install');
  const view = f.view();
  assert.equal(view.step, 'finish');
  assert.equal(view.busy, false);
  assert.match(view.html, /Installation failed/);
  assert.match(view.html, /publisher &lt;key&gt; is not pinned/);
  assert.doesNotMatch(view.html, /rolled back|Rollback|Launch the application now/);
  await f.click('finish');
  assert.equal(f.calls.at(-1)[0], 'close_installer_window');
});

test('Cancel on the welcome page uses the same native close command', async () => {
  const f = fixture();
  await f.show();
  await f.click('cancel');
  assert.equal(f.calls.at(-1)[0], 'close_installer_window');
});

test('the checked external key reaches install without a trust override', async () => {
  const f = fixture();
  const key = 'a'.repeat(64);
  await f.show();
  f.nodes.get('installer-publisher-key').value = key;
  await f.nodes.get('check-publisher-key').click();
  assert.deepEqual(f.calls.at(-1), ['verify_publisher_key', { publisherKey: key }]);
  assert.match(f.nodes.get('publisher-key-result').textContent, /matches the key/);
  await toPath(f);
  await f.click('next');
  await f.click('install');
  const [command, args] = f.calls.at(-1);
  assert.equal(command, 'start_install');
  assert.equal(args.publisherKey, key);
  assert.equal(Object.hasOwn(args.request, 'allowUntrusted'), false);
});

test('a key rejected by Windows is not passed to install', async () => {
  const f = fixture({ publisherKeyError: 'The supplied key does not match.' });
  await f.show();
  f.nodes.get('installer-publisher-key').value = 'b'.repeat(64);
  await f.nodes.get('check-publisher-key').click();
  assert.equal(f.nodes.get('publisher-key-result').textContent, 'The supplied key does not match.');
  await toPath(f);
  await f.click('next');
  await f.click('install');
  const [, args] = f.calls.at(-1);
  assert.equal(args.publisherKey, null);
});

test('editing the key clears the previous check for this window', async () => {
  const f = fixture();
  await f.show();
  const input = f.nodes.get('installer-publisher-key');
  input.value = 'c'.repeat(64);
  await f.nodes.get('check-publisher-key').click();
  input.value = 'wrong';
  input.input();
  await f.nodes.get('check-publisher-key').click();
  assert.match(f.nodes.get('publisher-key-result').textContent, /64-character/);
  await f.click('simulate');
  const [command, args] = f.calls.at(-1);
  assert.equal(command, 'preview_install');
  assert.equal(args.publisherKey, null);
});
test('live Setup dispatch keeps verification and integration below completion', async () => {
  let complete;
  const pendingInstall = new Promise((resolve) => { complete = resolve; });
  const f = fixture({ pendingInstall });
  await f.show();
  await toPath(f);
  await f.click('next');
  const installing = f.click('install');
  f.dispatch({ type: 'step_started', step: 'extract', label: 'Extracting payload' });
  f.dispatch({ type: 'progress', stage: 'extracted', completed: 1600, total: 1600 });
  assert.equal(f.nodes.get('progress-percent').textContent, '64%');
  assert.match(f.nodes.get('progress-detail').textContent, /KiB.*extracted/);
  f.dispatch({ type: 'progress', stage: 'integrating', completed: 1600, total: 1600 });
  assert.equal(f.nodes.get('progress-percent').textContent, '80%');
  f.dispatch({ type: 'step_completed', step: 'receipt' });
  assert.equal(f.nodes.get('progress-percent').textContent, '99%');
  complete({ success: true, installedFiles: 1, installedBytes: 1600 });
  await installing;
  assert.match(f.view().html, /id="install-progress-result".*value="100"/);
});
