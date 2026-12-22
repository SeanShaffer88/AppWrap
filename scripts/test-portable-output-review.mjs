// Original focused GUI orchestration regression checks. No native tool runs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../ui/studio.js', import.meta.url), 'utf8');
const start = source.indexOf('  const buildWasCanceled =');
const end = source.indexOf('  function confirmPortableReplacement(', start);
assert.ok(start >= 0 && end > start, 'canonical portable build function must exist');
const buildSource = source.slice(start, end);
const diagnosticStart = source.indexOf('  function typedBuildDiagnostic(');
const diagnosticEnd = source.indexOf('  function diagnostics(', diagnosticStart);
assert.ok(diagnosticStart >= 0 && diagnosticEnd > diagnosticStart);
const diagnosticSource = source.slice(diagnosticStart, diagnosticEnd);
const hash = 'a'.repeat(64);
async function scenario(options = {}) {
  const config = {
    output: 'C:/owned/App.paf.exe', sourceRoot: 'C:/owned/source', pngIcons: '',
    toolPins: options.noPins ? '' : JSON.stringify({ installerToolchain: { root: 'C:/owned/local-tools' } }),
    launcherIni: options.needsLauncher ? '[Launch]' : '',
  };
  const setupDraft = { sourceRoot: options.mismatchedRoots ? 'C:/owned/other' : config.sourceRoot, manifestText: 'definition', format: 'toml', output: 'C:/owned/Setup.exe', runtimeTemplate: '', signingKey: 'C:/owned/key', keyId: 'release', hardwareId: null };
  const paths = [config.output, `${config.output}.build.json`, setupDraft.output, `${setupDraft.output}.build.json`];
  const identities = paths.map((path) => ({ path, bytes: 42, sha256: hash }));
  const state = { busy: false, manifest: { package: { id: 'fixture', version: '1.0.0' } } };
  const studio = { portableMode: 'both' };
  const node = { textContent: '' };
  const calls = [];
  const notices = [];
  const context = {
    state, studio, $: () => node, setBusy(busy) { state.busy = busy; }, validateManifest: async () => {},
    window: { AppWrapProject:{captureProject:()=>({fixture:true})} },
    portableConfiguration: () => ({ ...config }), compileRequest: () => ({ ...setupDraft }),
    errorMessage: (error) => error.message, toast: (text) => notices.push(text),
    confirmPortableReplacement: async (actual) => {
      assert.equal(JSON.stringify(actual), JSON.stringify(identities));
      if (options.mutateAfterConfirmation) setupDraft.manifestText = 'changed';
      return !options.cancel;
    },
    invoke: async (command, request) => {
      if (command === 'studio_project_build_plan') {
        assert.equal(request.project.fixture,true);
        return {schemaVersion:1,mode:options.wrongPlan?'setup':'both',packageId:'fixture',packageVersion:'1.0.0'};
      }
      calls.push({ command, request });
      if (command === 'portable_output_review') {
        assert.equal(JSON.stringify(request.paths), JSON.stringify(paths));
        if (options.mutateDuringReview) config.output = 'C:/owned/changed.paf.exe';
        return options.invalidReview ? ['not an identity'] : identities;
      }
      assert.equal(command, 'build_portable');
      assert.equal(JSON.stringify(request.request.expectedOutputs), JSON.stringify(identities));
      assert.equal(request.request.setup.manifestText, 'definition');
      assert.equal(request.request.setup.sourceRoot, config.sourceRoot);
      if (options.cancelledInCompiler) throw {schemaVersion:1,code:'cancelled'};
      if (options.buildFailure) throw new Error('recoveryRequired: retained backup');
      if (options.typedFailure) throw {schemaVersion:1,severity:'error',code:'io',component:'combined',
        setting:'output',message:'Portable output is locked.',suggestion:'Close the program and retry.',
        details:'Private vendor log detail'};
      return { outputs: options.invalidResult ? [identities[0], identities[0], identities[0], identities[0]] : identities };
    },
  };
  const build = vm.runInNewContext(`(() => { ${diagnosticSource}; ${buildSource}; return buildPortable; })()`, context);
  await build();
  assert.equal(state.busy, false, 'busy must always release');
  return { calls, text: node.textContent, notices };
}

const success = await scenario();
assert.equal(success.calls.length, 2);
assert.ok(success.text.includes('Setup + PAF built'));
for (const options of [{ cancel: true }, { invalidReview: true }, { mutateDuringReview: true }, { mutateAfterConfirmation: true }]) {
  const result = await scenario(options);
  assert.equal(result.calls.filter((call) => call.command === 'build_portable').length, 0);
  assert.ok(!result.notices.some((text) => text.includes('completed')));
}
for (const options of [{ invalidResult: true }, { buildFailure: true }]) {
  const result = await scenario(options);
  assert.ok(!result.notices.some((text) => text.includes('completed')));
  assert.ok(!result.text.includes('No output was published'));
  assert.ok(result.text.includes('Build failed'));
}
for (const options of [{ noPins: true }, { needsLauncher: true }]) {
  const result = await scenario(options);
  assert.equal(result.calls.length, 0);
  assert.match(result.text, /trusted local Installer pins/);
}
const mismatched = await scenario({mismatchedRoots:true});
assert.equal(mismatched.calls.length, 0);
assert.match(mismatched.text, /Both packages must use the same source folder/);
const wrongPlan = await scenario({wrongPlan:true});
assert.equal(wrongPlan.calls.length,0);
assert.match(wrongPlan.text,/project build plan does not match/);
const typed = await scenario({typedFailure:true});
assert.match(typed.text, /Portable output is locked[.] Close the program and retry[.]/);
assert.ok(!typed.text.includes('Private vendor log detail'));
const cancelledInCompiler = await scenario({cancelledInCompiler:true});
assert.match(cancelledInCompiler.text, /Build cancelled before publication[.] Existing outputs were kept[.]/);
assert.ok(!cancelledInCompiler.notices.some((text) => text.includes('failed')));
console.log('Portable output review: 13 scenarios passed (no native execution).');
