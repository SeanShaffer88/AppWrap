import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../ui/app.js', import.meta.url), 'utf8');
const installer = source.slice(0, source.lastIndexOf('\ninitWindowChrome();'));
assert.ok(installer.length > 0 && installer.length < source.length);
const stages = ['welcome', 'license', 'components', 'path', 'ready', 'progress', 'finish'];

class Control {
  constructor(props) { Object.assign(this, props); }
  addEventListener(event, callback) { this[event] = callback; }
  setAttribute() {}
  removeAttribute() {}
  classList = { toggle() {} };
}

function fixture({ installError } = {}) {
  const calls = [];
  const nodes = new Map();
  const transient = ['install-directory', 'launch-after', 'verbose-install'];
  const stepHeaders = stages.map((step) => new Control({ dataset: { step } }));
  let buttons = [];
  let scopes = [];
  let approved = [];
  const index = new Control({
    querySelector: (selector) => stepHeaders.find((node) => selector.includes('"' + node.dataset.step + '"')),
    querySelectorAll: () => stepHeaders,
  });
  nodes.set('step-list', index);
  nodes.set('installer-step', new Control({ querySelectorAll: (selector) => selector === '[data-action]' ? buttons : [] }));
  for (const id of ['compiler-view', 'installer-view', 'installer-name', 'installer-version', 'installer-title', 'trust-card', 'installer-icon', 'installer-banner', 'health-dashboard', 'installer-log', 'log-output', 'compiler-status']) {
    nodes.set(id, new Control({ style: {} }));
  }

  const context = vm.createContext({
    document: {
      body: { dataset: {} },
      getElementById: (id) => nodes.get(id) ?? null,
      querySelectorAll: (selector) => selector === 'input[name="scope"]' ? scopes
        : selector === '[data-approve-action]:checked' ? approved : [],
    },
    window: {},
    __TAURI__: { core: { invoke: async (command,args) => {
      calls.push([command, JSON.parse(JSON.stringify(args))]);
      if (command === 'start_install' && installError) throw new Error(installError);
      return { success: true, installedFiles: args.request?.simulate ? 0 : 1 };
    } } },
    draw: (step, request, verbose) => {
      for (const id of transient) nodes.delete(id);
      scopes = [];
      approved = [];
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
  vm.runInContext(installer + '\nrenderStep = () => { draw(state.step, state.request, state.verbose); wireStep(); };', context);
  const show = (install = {}) => {
    context.input = {
      manifest: { package: { id: 'demo', name: 'Demo', version: '1.0.0' }, install, components: [{ id: 'core', required: true }], files: [] },
      branding: { icon: { mime: 'image/png', dataBase64: '' }, banner: { mime: 'image/png', dataBase64: '' } },
    };
    return vm.runInContext('showInstaller(input)', context);
  };
  const click = (action) => buttons.find((button) => button.dataset.action === action).click();
  return {
    show, click, calls, nodes,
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
