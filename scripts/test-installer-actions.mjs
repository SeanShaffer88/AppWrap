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

function fixture({ installError, publisherKeyError, pendingInstall, components = [{ id: 'core', required: true }] } = {}) {
  const calls = [];
  const startupCalls = [];
  const nodes = new Map();
  const transient = ['install-directory', 'launch-after', 'verbose-install', 'installer-publisher-key', 'check-publisher-key', 'publisher-key-result'];
  const stepHeaders = stages.map((step) => new Control({ dataset: { step } }));
  let buttons = [];
  let scopes = [];
  let componentControls = [];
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
        : selector === '[data-component]' ? componentControls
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
    draw: (step, request, verbose, componentMarkup) => {
      for (const id of transient) nodes.delete(id);
      scopes = [];
      componentControls = [];
      approved = [];
      if (step === 'components') {
        const checkedIds = new Set([...componentMarkup.matchAll(/id="component-([^"]+)"[^>]*\bchecked\b/g)].map(match => match[1]));
        componentControls = components.map(({ id }) => new Control({ dataset: { component: id }, checked: checkedIds.has(id) }));
      }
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
      buttons = ({ welcome: ['next','simulate','cancel'], components: ['back','next'], path: ['back','next'], ready: ['back','install'], finish: ['finish'] }[step] ?? [])
        .map((action) => new Control({ dataset: { action } }));
    },
  });
  vm.runInContext(ribbonSource, context);
  vm.runInContext(installer + '\nrenderStep = () => { draw(state.step, state.request, state.verbose, state.step === "components" ? renderComponents() : ""); wireStep(); };', context);
  const show = async (install = {}, upgradeReview) => {
    context.input = {
      manifest: { package: { id: 'demo', name: 'Demo', version: '1.0.0' }, install, components, files: [] },
      branding: { icon: { mime: 'image/png', dataBase64: '' }, banner: { mime: 'image/png', dataBase64: '' } },
      upgradeReview,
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
    selectedComponents: () => [...vm.runInContext('renderComponents()', context).matchAll(/id="component-([^"]+)"[^>]*\bchecked\b/g)].map(match => match[1]),
    componentHtml: () => vm.runInContext('renderComponents()', context),
    readyHtml: () => vm.runInContext('renderReady()', context),
    selectComponent: (id, checked) => {
      const control = componentControls.find((node) => node.dataset.component === id);
      assert.ok(control, 'component control must exist');
      control.checked = checked;
      control.change();
    },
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


test('optional dependency availability does not opt users into other components', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'samples', default: true, depends_on: ['core'] },
    { id: 'docs', default: false, depends_on: ['core'] },
    { id: 'tools', default: false, depends_on: ['samples'] },
    { id: 'tool-data', default: false, depends_on: ['tools'] },
    { id: 'standalone', default: true },
  ] });
  await f.show();
  await f.click('next');
  const expect = (...ids) => assert.deepEqual(f.selectedComponents().sort(), ids.sort());
  expect('core', 'samples', 'standalone');
  f.selectComponent('samples', false);
  expect('core', 'standalone');
  f.selectComponent('samples', true);
  expect('core', 'samples', 'standalone');
  f.selectComponent('tool-data', true);
  expect('core', 'samples', 'standalone');
  f.selectComponent('tools', true);
  expect('core', 'samples', 'standalone', 'tools');
  f.selectComponent('tool-data', true);
  expect('core', 'samples', 'standalone', 'tools', 'tool-data');
  f.selectComponent('samples', false);
  expect('core', 'standalone');
  f.selectComponent('samples', true);
  expect('core', 'samples', 'standalone');
  await f.click('next');
  await f.click('back');
  expect('core', 'samples', 'standalone');
  f.selectComponent('samples', false);
  await f.click('next');
  await f.click('next');
  await f.click('install');
  const request = f.calls.find(([cmd]) => cmd === 'start_install')[1].request;
  assert.deepEqual(request.components.sort(), ['core', 'standalone']);
});

test('required/default dependency closure is initially selected, and required closure cannot be removed', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: false, depends_on: ['support'] },
    { id: 'support', default: false, depends_on: ['base'] },
    { id: 'base', default: false },
    { id: 'samples', default: true, depends_on: ['optional-data'] },
    { id: 'optional-data', default: false },
    { id: 'docs', default: false, depends_on: ['support'] },
  ] });
  await f.show();
  await f.click('next');
  const expect = (...ids) => assert.deepEqual(f.selectedComponents().sort(), ids.sort());
  expect('core', 'support', 'base', 'samples', 'optional-data');
  for (const id of ['core', 'support', 'base']) {
    assert.match(f.componentHtml(), new RegExp('id="component-' + id + '"[^>]*checked[^>]*disabled'));
    // A synthetic disabled control event must still not deselect a required dependency.
    f.selectComponent(id, false);
    expect('core', 'support', 'base', 'samples', 'optional-data');
  }
  f.selectComponent('optional-data', false);
  expect('core', 'support', 'base');
  f.selectComponent('optional-data', true);
  expect('core', 'support', 'base', 'optional-data');
  await f.click('next');
  await f.click('next');
  await f.click('install');
  const request = f.calls.find(([cmd]) => cmd === 'start_install')[1].request;
  assert.deepEqual(request.components.sort(), ['core', 'optional-data']);
});


test('review-required upgrade displays the closure of retained selections, not new optional defaults', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'new-required', required: true, depends_on: ['support'] },
    { id: 'support', default: false, depends_on: ['base'] },
    { id: 'base', default: false },
    { id: 'retained', default: false, depends_on: ['retained-data'] },
    { id: 'retained-data', default: false },
    { id: 'new-default', default: true, depends_on: ['core'] },
  ] });
  // previous_install_preferences includes the candidate's required roots,
  // but it does not expand their or the retained optional dependencies.
  const previous = {
    directory: 'C:/Fixture',
    components: ['core', 'new-required', 'retained'],
    shortcuts: { 'desktop:Shared': false },
  };
  await f.show({}, { status: 'reviewRequired', reason: 'Component selection changed', previous });
  const expected = ['base', 'core', 'new-required', 'retained', 'retained-data', 'support'];
  await f.click('next');
  assert.deepEqual(f.selectedComponents().sort(), expected);
  for (const id of ['new-required', 'support', 'base']) {
    assert.match(f.componentHtml(), new RegExp('id="component-' + id + '"[^>]*checked[^>]*disabled'));
  }
  assert.doesNotMatch(f.componentHtml(), /id="component-new-default"[^>]*checked/);
  await f.click('next');
  assert.equal(f.nodes.get('install-directory').value, previous.directory);
  await f.click('next');
  await f.click('install');
  const request = f.calls.find(([cmd]) => cmd === 'start_install')[1].request;
  // Retained-data is newly projected from the retained root. The review still
  // displays it; the planner adds it if that root is compatible.
  assert.deepEqual(request.components.sort(), ['core', 'new-required', 'retained']);
  assert.deepEqual(request.shortcuts, previous.shortcuts);
});

test('untouched incompatible optional default sends only roots; implicit dependencies remain display-only', async () => {
  const components = [
    { id: 'core', required: true, default: true },
    { id: 'extra-data', default: false, condition: true },
    { id: 'optional', default: true, condition: false, depends_on: ['extra-data'] },
  ];
  for (const simulate of [true, false]) {
    const f = fixture({ components });
    await f.show();
    // The wizard is a declaration view. The Rust planner evaluates conditions.
    assert.match(f.componentHtml(), /id="component-extra-data"[^>]*checked/);
    if (simulate) {
      await f.click('simulate');
    } else {
      await toPath(f);
      await f.click('next');
      await f.click('install');
    }
    const [command, { request }] = f.calls.find(([cmd]) => ['preview_install', 'start_install'].includes(cmd));
    assert.equal(command, simulate ? 'preview_install' : 'start_install');
    assert.deepEqual(request.components.sort(), ['core', 'optional']);
    // Exact Rust planner test for this input excludes both optional and extra-data.
  }
});

test('explicitly selecting an orphaned prerequisite creates its own root', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'extra-data', default: false, condition: true },
    { id: 'optional', default: true, condition: false, depends_on: ['extra-data'] },
  ] });
  await f.show();
  await f.click('next');
  f.selectComponent('optional', false);
  assert.doesNotMatch(f.componentHtml(), /id="component-extra-data"[^>]*checked/);
  f.selectComponent('extra-data', true);
  assert.match(f.componentHtml(), /id="component-extra-data"[^>]*checked/);
  f.selectComponent('optional', true);
  f.selectComponent('optional', false);
  assert.match(f.componentHtml(), /id="component-extra-data"[^>]*checked/);
  // Selecting the incompatible default again must not erase the separately
  // chosen compatible root when the backend filters that default.
  f.selectComponent('optional', true);
  await f.click('next');
  await f.click('next');
  assert.match(f.readyHtml(), /Components<\/span><strong>3 selected/);
  await f.click('install');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'start_install')[1].request.components.sort(), ['core', 'extra-data', 'optional']);
});

test('shared implicit transitive dependencies follow selected roots without becoming independent choices', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'base', default: false },
    { id: 'shared', default: false, depends_on: ['base'] },
    { id: 'first', default: true, condition: false, depends_on: ['shared'] },
    { id: 'second', default: true, condition: true, depends_on: ['shared'] },
    { id: 'third', default: false, depends_on: ['shared'] },
  ] });
  await f.show();
  await f.click('next');
  f.selectComponent('first', false);
  assert.match(f.componentHtml(), /id="component-shared"[^>]*checked/);
  f.selectComponent('third', true);
  f.selectComponent('second', false);
  assert.match(f.componentHtml(), /id="component-shared"[^>]*checked/);
  // Unchecking a transitive dependency removes every root which needs it.
  f.selectComponent('base', false);
  for (const id of ['first', 'second', 'third', 'shared', 'base']) {
    assert.doesNotMatch(f.componentHtml(), new RegExp('id="component-' + id + '"[^>]*checked'));
  }
  await f.click('next');
  await f.click('next');
  await f.click('install');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'start_install')[1].request.components.sort(), ['core']);
});

test('retained compatible receipt components remain explicit on manual upgrade', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'extra-data', default: false, condition: true },
    { id: 'retained', default: false, condition: false, depends_on: ['extra-data'] },
    { id: 'new-default', default: true },
  ] });
  await f.show({}, { status: 'reviewRequired', reason: 'Review', previous: {
    directory: 'C:/Fixture', components: ['core', 'retained', 'extra-data'], shortcuts: {},
  } });
  await f.click('next');
  f.selectComponent('retained', false);
  assert.match(f.componentHtml(), /id="component-extra-data"[^>]*checked/);
  assert.doesNotMatch(f.componentHtml(), /id="component-new-default"[^>]*checked/);
  await f.click('next');
  await f.click('next');
  await f.click('install');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'start_install')[1].request.components.sort(), ['core', 'extra-data']);
});
test('a remaining compatible root submits itself while the UI shows the implicit shared closure', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'base', default: false },
    { id: 'shared', default: false, depends_on: ['base'] },
    { id: 'first', default: true, condition: false, depends_on: ['shared'] },
    { id: 'second', default: true, condition: true, depends_on: ['shared'] },
    { id: 'third', default: false, depends_on: ['shared'] },
  ] });
  await f.show();
  await f.click('next');
  f.selectComponent('third', true);
  f.selectComponent('first', false);
  f.selectComponent('second', false);
  for (const id of ['third', 'shared', 'base']) {
    assert.match(f.componentHtml(), new RegExp('id="component-' + id + '"[^>]*checked'));
  }
  assert.match(f.componentHtml(), /Included dependency/);
  await f.click('next');
  await f.click('next');
  assert.match(f.readyHtml(), /Components<\/span><strong>4 selected/);
  await f.click('install');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'start_install')[1].request.components.sort(), ['core', 'third']);
});
test('manual upgrade does not turn newly projected retained-root dependencies into receipt choices', async () => {
  for (const compatible of [false, true]) {
    for (const simulate of [true, false]) {
      const f = fixture({ components: [
        { id: 'core', required: true, default: true },
        { id: 'new-data', default: false, condition: true },
        { id: 'retained', default: false, condition: compatible, depends_on: ['new-data'] },
        { id: 'new-default', default: true },
      ] });
      await f.show({}, { status: 'reviewRequired', reason: 'Review', previous: {
        directory: 'C:/Fixture', components: ['core', 'retained'], shortcuts: {},
      } });
      assert.match(f.componentHtml(), /id="component-new-data"[^>]*checked/);
      assert.doesNotMatch(f.componentHtml(), /id="component-new-default"[^>]*checked/);
      if (simulate) {
        await f.click('simulate');
      } else {
        await toPath(f);
        await f.click('next');
        assert.match(f.readyHtml(), /Components<\/span><strong>3 selected/);
        await f.click('install');
      }
      // Rust adds new-data when retained is compatible, and filters retained
      // without its unrequested new-data when it is incompatible.
      assert.deepEqual(f.calls.find(([cmd]) => cmd === (simulate ? 'preview_install' : 'start_install'))[1].request.components.sort(), ['core', 'retained']);
    }
  }
});

test('genuinely retained compatible receipt ID stays independent of incompatible retained root', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'prior-data', default: false, condition: true },
    { id: 'retained', default: false, condition: false, depends_on: ['prior-data'] },
    { id: 'new-default', default: true },
  ] });
  await f.show({}, { status: 'reviewRequired', reason: 'Review', previous: {
    directory: 'C:/Fixture', components: ['core', 'retained', 'prior-data'], shortcuts: {},
  } });
  await f.click('simulate');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'preview_install')[1].request.components.sort(), ['core', 'prior-data', 'retained']);
});

test('manual unchecking retained root removes only newly implicit dependencies, not prior receipt IDs', async () => {
  const f = fixture({ components: [
    { id: 'core', required: true, default: true },
    { id: 'new-data', default: false },
    { id: 'prior-data', default: false },
    { id: 'retained', default: false, depends_on: ['new-data', 'prior-data'] },
  ] });
  await f.show({}, { status: 'reviewRequired', reason: 'Review', previous: {
    directory: 'C:/Fixture', components: ['core', 'retained', 'prior-data'], shortcuts: {},
  } });
  await f.click('next');
  f.selectComponent('retained', false);
  assert.doesNotMatch(f.componentHtml(), /id="component-new-data"[^>]*checked/);
  assert.match(f.componentHtml(), /id="component-prior-data"[^>]*checked/);
  await f.click('next');
  await f.click('next');
  await f.click('install');
  assert.deepEqual(f.calls.find(([cmd]) => cmd === 'start_install')[1].request.components.sort(), ['core', 'prior-data']);
});