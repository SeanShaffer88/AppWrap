// Original focused GUI orchestration regression checks. No native tool runs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../ui/studio.js', import.meta.url), 'utf8');
const start = source.indexOf('  function portableRequest(');
const end = source.indexOf('  function confirmPortableReplacement(', start);
assert.ok(start >= 0 && end > start, 'canonical portable build function must exist');
const buildSource = source.slice(start, end);
const hash = 'a'.repeat(64);
async function scenario(options = {}) {
  const config = {
    output: 'C:/owned/App.paf.exe', name: 'Fixture on USB', sourceRoot: 'C:/owned/source', pngIcons: '',
    toolPins: options.noPins ? '' : JSON.stringify({ installerToolchain: { root: 'C:/owned/local-tools' } }),
    launcherIni: options.needsLauncher ? '[Launch]' : '',
  };
  const setupDraft = { manifestText: 'definition', format: 'toml', output: 'C:/owned/Setup.exe', runtimeTemplate: '', signingKey: 'C:/owned/key', keyId: 'release', hardwareId: null };
  const paths = [config.output, config.output + '.build.json', ...(options.onlyPaf ? [] : [setupDraft.output, setupDraft.output + '.build.json'])];
  const identities = paths.map((path) => ({ path, bytes: 42, sha256: hash }));
  const state = { busy: false, manifest: { package: { id: 'fixture', version: '1.0.0' } } };
  const studio = { portableMode: 'both' };
  const node = { textContent: '' };
  const calls = [];
  const notices = [];
  const log = [];
  let artifacts = [];
  const context = {
    resetBuildReport() { log.length = 0; artifacts = []; },
    appendLog: (message) => log.push(message),
    renderBuildArtifacts(outputs, note, portable) { artifacts = { outputs, note, portable }; },
    pafCheck: 0, setPafFooter() {}, state, studio, $: (id) => id === 'paf-readiness-status' ? node : {}, setBusy(busy) { state.busy = busy; }, validateManifest: async () => {},
    portableConfiguration: () => ({ ...config }), compileRequest: () => ({ ...setupDraft }),
    errorMessage: (error) => error.message, toast: (text) => notices.push(text),
    confirmPortableReplacement: async (actual) => {
      assert.equal(JSON.stringify(actual), JSON.stringify(identities));
      if (options.mutateAfterConfirmation) setupDraft.manifestText = 'changed';
      return !options.cancel;
    },
    invoke: async (command, request) => {
      calls.push({ command, request });
      if (command === 'portable_output_review') {
        assert.equal(JSON.stringify(request.paths), JSON.stringify(paths));
        if (options.mutateDuringReview) config.output = 'C:/owned/changed.paf.exe';
        return options.invalidReview ? ['not an identity'] : identities;
      }
      assert.equal(command, 'build_portable');
      assert.equal(request.request.portable.metadata.name, 'Fixture on USB');
      assert.equal(JSON.stringify(request.request.expectedOutputs), JSON.stringify(identities));
      if (options.onlyPaf) assert.equal(request.request.setup, null);
      else assert.equal(request.request.setup.manifestText, 'definition');
      if (options.buildFailure) throw new Error('recoveryRequired: retained backup');
      return { outputs: options.invalidResult ? [identities[0], identities[0], identities[0], identities[0]] : identities };
    },
  };
  const build = vm.runInNewContext(`(() => { ${buildSource}; return buildPortable; })()`, context);
  await build(options.onlyPaf ? "paf" : undefined);
  assert.equal(state.busy, false, 'busy must always release');
  return { calls, text: node.textContent, notices, artifacts, log };
}

const success = await scenario();
assert.equal(success.calls.length, 2);
assert.ok(success.text.includes('Setup + PAF built'));
assert.equal(success.artifacts.outputs.length, 4);
assert.ok(success.artifacts.outputs.every((item) => item.bytes === 42 && item.sha256 === hash));
assert.equal(success.artifacts.portable, true);
assert.match(success.artifacts.note, /not tested/);
assert.match(success.log.at(-1), /recorded file identities/);
for (const options of [{ cancel: true }, { invalidReview: true }, { mutateDuringReview: true }, { mutateAfterConfirmation: true }]) {
  const result = await scenario(options);
  assert.equal(result.calls.filter((call) => call.command === 'build_portable').length, 0);
  assert.ok(!result.notices.some((text) => text.includes('completed')));
  assert.equal(result.artifacts.length, 0);
  assert.match(result.log.at(-1), /cancelled|failed/);
}
for (const options of [{ invalidResult: true }, { buildFailure: true }]) {
  const result = await scenario(options);
  assert.ok(!result.notices.some((text) => text.includes('completed')));
  assert.equal(result.artifacts.length, 0);
  assert.match(result.log.at(-1), /cancelled|failed/);
  assert.ok(!result.text.includes('No output was published'));
  assert.ok(result.text.includes('Build failed'));
}
for (const options of [{ noPins: true }, { needsLauncher: true }]) {
  const result = await scenario(options);
  assert.equal(result.calls.length, 0);
  assert.match(result.text, /trusted local Installer pins/);
}
const onlyPaf = await scenario({onlyPaf:true});
assert.equal(onlyPaf.artifacts.outputs.length, 2);
assert.match(onlyPaf.text, /PAF built/);
assert.doesNotMatch(onlyPaf.text, /Setup \+ PAF/);
console.log('Portable output review: 10 scenarios passed (no native execution).');
