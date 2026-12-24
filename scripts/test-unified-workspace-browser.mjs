import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.APPWRAP_PLAYWRIGHT || 'playwright-core');
const ui = fileURLToPath(new URL('../ui/', import.meta.url));
const origin = 'https://appwrap-unified.test';
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png' };
const evidence = process.env.APPWRAP_UNIFIED_EVIDENCE;
if (evidence) await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({ executablePath: process.env.APPWRAP_CHROMIUM || undefined, headless: true,
  args: ['--disable-background-networking', '--disable-component-update', '--no-first-run'] });

try {
  for (const [width, height, scale] of [[820,600,1],[760,560,1],[550,400,1.5],[430,330,2]]) {
    const ctx = await browser.newContext({viewport:{width,height},deviceScaleFactor:scale});
    await ctx.route('**/*', async (route) => {
      try {
        const url = new URL(route.request().url());
        assert.equal(url.origin, origin);
        const f = path.resolve(ui, '.' + decodeURIComponent(url.pathname));
        const relative = path.relative(ui,f);
        assert.ok(relative && !relative.startsWith('..') && !path.isAbsolute(relative));
        await route.fulfill({body:await readFile(f),contentType:mime[path.extname(f)]||'text/plain'});
      } catch {await route.abort();}
    });
    await ctx.addInitScript(() => {
      const app = { package:{id:'sample',name:'Sample',version:'1.0.0',publisher:'Fixture'}, install:{default_scope:'per_user',default_dir:'{localappdata}\\Fixture'},components:[],files:[],actions:[],security:{} };
      globalThis.calls = [];
      globalThis.paths = ['C:/Fixtures/ToCancel','C:\\Fixtures\\Application','C:\\Output'];
      globalThis.__TAURI__ = {
        window:{getCurrentWindow:()=>({label:'main',onDragDropEvent:async cb => {globalThis.dropFixture=cb; return ()=>{};}})},
        event:{listen:async(name,handler,options)=>{
          if (name === 'build://cancel-ready' && options?.target !== 'main') throw new Error('Native readiness requires the owner window target.');
          globalThis.buildListeners ??= new Map();
          buildListeners.set(name,handler);
          return ()=>buildListeners.delete(name);
        }},core:{invoke:async(command,args)=>{
          calls.push([command,args]);
          switch(command) {
            case 'app_mode': return 'compiler';
            case 'reveal_startup_window': globalThis.firstPresented = { route: args.route, mode: document.body.dataset.mode, unified: window.AppWrapUnified.mounted, visible: !document.querySelector('#unified-workspace').hidden }; return {};
            case 'choose_directory': return paths.shift();
            case 'inspect_studio_source': {
              const answer = {status:'complete',inventory:{root:args.sourceRoot,files:[{source:'Fixture.exe',bytes:4000},{source:'Helper.exe',bytes:400},{source:'Legacy.exe',bytes:600},{source:'Fixture.runtimeconfig.json',bytes:200},{source:'WebView2Loader.dll',bytes:600},{source:'vcruntime140_1.dll',bytes:700}],totalBytes:6500},
                metadata:{candidates:[{relativePath:'Fixture.exe',architecture:'x64',name:'Fixture Tool',version:'2.0.0.17',publisher:'Fixture Publisher',description:'Test fixture',applicationIcon:{width:256,height:256,bitDepth:32},runtimeHints:{dotNet:{kind:'shared_frameworks',frameworks:[{name:'Microsoft.WindowsDesktop.App',version:'8.0.0'}],rollForward:'Minor'},adjacentWebview2Loader:true}},{relativePath:'Helper.exe',architecture:'x64',runtimeHints:{dotNet:{kind:'included_frameworks'},adjacentWebview2Loader:false}},{relativePath:'Legacy.exe',architecture:'x64'}],truncated:false}};
              if (args.sourceRoot.endsWith('PortableFixtureReady')) answer.metadata.portableApps = {
                appId:'ExamplePortable', name:'Package name must not replace manual input',
                displayVersion:'3.0.0', publisher:'Detected publisher', appOnlySelection:false,
                iconPath:'App/AppInfo/appicon.ico'
              };
              if (args.sourceRoot.endsWith('ToCancel')) return new Promise(resolve => {globalThis.releaseCanceledInspection=()=>resolve(answer);});
              return answer;
            }
            case 'cancel_studio_source': return {status:'requested'};
            case 'validate_manifest': {
              if (args.format !== 'json') return app;
              const inspected = JSON.parse(args.manifestText);
              if (inspected.package?.version === '') throw 'JSON error: version must be non-empty ASCII at line 6 column 17';
              return {...app,...inspected};
            }
            case 'system_appearance':return {};
            case 'studio_environment':return {defaultSigningKey:'C:\\Key\\appwrap.key'};
            case 'studio_recovery_status':return {drafts:[],unreadableDrafts:[],interruptedBuilds:[]};
            case 'studio_write_draft':return args.draft;
            case 'choose_save_file':return 'C:\\Fixtures\\version.awproj';
            case 'studio_discard_draft':return true;
            case 'studio_save_project': {
              const receipt = {path:args.path,kind:args.kind,fingerprint:{},savedAtMs:Date.now()};
              globalThis.savedVersionFixture = {...receipt,project:structuredClone(args.project)};
              return receipt;
            }
            case 'studio_open_project':return structuredClone(globalThis.savedVersionFixture);
            case 'recommendations':return [];
            case 'create_signing_key':return {path:'C:\\Key\\appwrap.key',created:true};
            case 'studio_project_build_plan': {
              const snapshot = args.project;
              const manifest = JSON.parse(snapshot.manifest.text);
              return {schemaVersion:1,mode:snapshot.studio?.portable?.outputMode||'setup',
                packageId:manifest.package.id, packageVersion:manifest.package.version};
            }
            case 'analyze_package': return { issues:[], errorCount:0 };
            case 'cancel_studio_build':
              if (args.buildId !== globalThis.mockActiveBuild) return 'notActive';
              return 'requested';
            case 'compile_package':
              if (globalThis.mockWaitForCancel) {
                globalThis.mockActiveBuild = args.buildId;
                buildListeners.get('build://cancel-ready')?.({payload:args.buildId});
                return new Promise((resolve,reject)=>{
                  globalThis.finishMockCancellation = () => reject({schemaVersion:1,code:'cancelled'});
                });
              }
              if (globalThis.failBuild) throw {schemaVersion:1,severity:'error',code:'io',component:'windows_installer',
                setting:'output',message:'Fixture output is locked.',suggestion:'Close the program using the output and retry.',
                details:'Detailed local log entry, not a workspace banner.'};
              return {output:args.request.output,bytes:12345,sha256:'a'.repeat(64),archive_sha256:'b'.repeat(64),elapsed_ms:30};
            case 'save_build_receipt':return args.output+'.receipt.json';
            case 'open_output_folder':return null;
            default: return null;
          }
        }}
      };
    });
    const page = await ctx.newPage();
    const errors=[]; page.on('pageerror',(e)=>errors.push(e.message));
    await page.goto(origin+'/index.html');
    await page.waitForFunction(() => globalThis.firstPresented);
    assert.deepEqual(await page.evaluate(() => firstPresented), { route: 'studio', mode: 'compiler', unified: true, visible: true });
    assert.equal(await page.evaluate(() => calls.filter(([cmd]) => cmd === 'reveal_startup_window').length), 1);
    await page.locator('#unified-workspace').waitFor();
    assert.equal(await page.locator('.wizard-nav').isVisible(),false);
    assert.equal(await page.locator('.ide-view').isVisible(),false);
    assert.equal(await page.locator('#modal-root [role="dialog"]').count(),0);
    assert.equal(await page.locator('#unified-advanced').getAttribute('open'),null);
    const theme = await page.evaluate(() => {
      const body = getComputedStyle(document.body);
      const button = getComputedStyle(document.querySelector('#output-build-button'));
      const selected = getComputedStyle(document.querySelector('#output-mode-setup'));
      const status = getComputedStyle(document.querySelector('#unified-source-status'));
      const drop = getComputedStyle(document.querySelector('#unified-drop-zone'));
      const contrast = (a,b) => {
        const lum = (v) => v.match(/\d+/g).slice(0,3).map(Number).map(i=>{
          const c=i/255; return c<=0.04045?c/12.92:((c+0.055)/1.055)**2.4;
        }).reduce((l,c,i)=>l+c*[0.2126,0.7152,0.0722][i],0);
        const x=lum(a), y=lum(b);
        return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05);
      };
      return { backdrop:body.getPropertyValue('--bg').trim(), drop:drop.backgroundColor,
        selected:selected.backgroundColor, button:button.backgroundColor,
        buttonContrast:contrast(button.color,button.backgroundColor),
        hintContrast:contrast(status.color,drop.backgroundColor) };
    });
    assert.equal(theme.backdrop,'#0b0b0d');
    assert.equal(theme.drop,'rgb(24, 24, 27)');
    assert.equal(theme.selected,'rgb(82, 82, 91)');
    assert.equal(theme.button,'rgb(54, 54, 58)');
    assert.ok(theme.buttonContrast >= 4.5 && theme.hintContrast >= 4.5);
    assert.equal(await page.locator('#package-name').getAttribute('placeholder'),'e.g. MyApp');
    assert.equal(await page.locator('#output-build-button').getAttribute('title'),'Select app folder first');
    assert.equal(await page.locator('#include-files').isVisible(),false);
    const dropZone = page.locator('#unified-drop-zone');
    await dropZone.hover();
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#unified-drop-zone')).backgroundColor==='rgb(35, 35, 38)');
    await dropZone.dispatchEvent('dragenter');
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#unified-drop-zone')).backgroundColor==='rgb(48, 48, 54)');
    assert.equal(await page.locator('#unified-drop-heading').textContent(),'Drop here');
    assert.equal(await dropZone.evaluate(node=>getComputedStyle(node).borderTopStyle),'solid');
    await dropZone.dispatchEvent('dragleave');
    assert.equal(await page.locator('#unified-drop-heading').textContent(),'Drop your application folder here');
    await page.waitForFunction(() => typeof dropFixture === 'function');
    await page.evaluate(() => dropFixture({ payload:{ type:'drop', paths:['C:/Outside'], position:{ x:0, y:0 } } }));
    assert.equal(await page.evaluate(() => calls.some(([command]) => command === 'inspect_studio_source')),false);
    await page.locator('#unified-choose-source').focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => typeof releaseCanceledInspection === 'function');
    assert.equal(await page.locator('#unified-choose-source').textContent(),'Cancel inspection');
    await page.locator('#unified-choose-source').click();
    assert.match(await page.locator('#unified-source-status').textContent(),/canceled/);
    await page.evaluate(()=>releaseCanceledInspection());
    await page.waitForFunction(()=>document.querySelector('#unified-choose-source').textContent==='Choose Folder');
    assert.equal(await page.locator('#unified-source-path').textContent(),'Drop a folder or click Choose Folder');
    const scanIds = await page.evaluate(()=>calls.filter(([name])=>name==='inspect_studio_source'||name==='cancel_studio_source').map(([,args])=>args.scanId));
    assert.equal(scanIds.length,2);
    assert.equal(scanIds[0],scanIds[1]);
    await page.locator('#unified-choose-source').focus();
    await page.keyboard.press('Enter');
    await page.locator('#unified-executable').waitFor();
    assert.equal(await page.getByRole('textbox',{name:'App name',exact:true}).count(),1);
    assert.equal(await page.getByRole('textbox',{name:'Version',exact:true}).count(),1);
    assert.equal(await page.locator('#unified-executable').inputValue(),'');
    await page.waitForFunction(() => document.querySelector('#unified-inline').textContent === 'Enter the app version, for example 1.0.0.');
    assert.equal(await page.locator('#package-version').inputValue(),'');
    const hints = await page.locator('#unified-source-status').textContent();
    for (const hint of ['.NET metadata','WebView2 loader','Visual C++ runtime files','not verified prerequisites']) assert.ok(hints.includes(hint));
    await page.locator('#unified-executable').selectOption('Fixture.exe');
    assert.match(await page.locator('#unified-source-status').textContent(),/256 x 256, 32-bit/);
    const selectedHints = await page.locator('#unified-source-status').textContent();
    assert.match(selectedHints,/Microsoft.WindowsDesktop.App 8\.0\.0/);
    assert.match(selectedHints,/Declared roll-forward: Minor/);
    assert.match(selectedHints,/does not identify an installed or required WebView2 runtime/);
    assert.equal(await page.locator('#branding-icon').inputValue(),'');
    assert.equal(await page.locator('#package-name').inputValue(),'Fixture Tool');
    const snapshot = await page.evaluate(() => {
      const value = AppWrapProject.captureBuildInputs();
      const request = compileRequest();
      return {
        manifestMatch: value.manifest.text === request.manifestText,
        sourceMatch: value.build.sourceRoot === request.sourceRoot,
        frozen: [value, value.manifest, value.build, request].every(Object.isFrozen),
        savedOverwrite: Object.hasOwn(value.build,'overwrite'),
      };
    });
    assert.deepEqual(snapshot,{manifestMatch:true,sourceMatch:true,frozen:true,savedOverwrite:false});
    assert.equal(await page.locator('#package-version').inputValue(),'2.0.0.17');
    assert.equal(await page.locator('#package-publisher').inputValue(),'Fixture Publisher');
    const manifest = JSON.parse(await page.locator('#manifest-editor').inputValue());
    assert.equal(manifest.package.main_executable,'Fixture.exe');
    assert.equal(manifest.install.launch_after_install,false);
    assert.equal(manifest.install.default_scope,'per_user');
    assert.equal(manifest.prerequisites,undefined);
    assert.deepEqual(manifest.install.architectures,['x64']);
    await page.locator('#unified-executable').selectOption('Helper.exe');
    assert.match(await page.locator('#unified-source-status').textContent(),/declares included frameworks/);
    assert.doesNotMatch(await page.locator('#unified-source-status').textContent(),/WindowsDesktop|WebView2/);
    await page.locator('#unified-executable').selectOption('Legacy.exe');
    const genericHints = await page.locator('#unified-source-status').textContent();
    assert.match(genericHints,/Package file list: .NET metadata/);
    assert.match(genericHints,/not verified prerequisites for the selected executable/);
    assert.doesNotMatch(genericHints,/WindowsDesktop|This executable imports/);
    await page.locator('#unified-executable').selectOption('__none__');
    const dataOnly = JSON.parse(await page.locator('#manifest-editor').inputValue());
    assert.equal(dataOnly.package.main_executable,undefined);
    assert.deepEqual(dataOnly.install.architectures,[]);
    await page.locator('#unified-executable').selectOption('Fixture.exe');
    await page.locator('#unified-advanced > summary').click();
    await page.locator('#disclosure-options > summary').click();
    await page.locator('#target-architecture').selectOption('arm64');
    await page.locator('#unified-advanced > summary').click();
    await page.locator('#unified-executable').selectOption('Helper.exe');
    await page.locator('#unified-executable').selectOption('Fixture.exe');
    assert.deepEqual(JSON.parse(await page.locator('#manifest-editor').inputValue()).install.architectures,['arm64']);
    await page.locator('#unified-advanced > summary').click();
    await page.locator('#disclosure-package > summary').click();
    await page.locator('#package-publisher').fill('');
    await page.locator('#unified-executable').selectOption('Helper.exe');
    await page.locator('#unified-executable').selectOption('Fixture.exe');
    assert.equal(await page.locator('#package-publisher').inputValue(),'');
    assert.equal(await page.locator('#package-publisher').getAttribute('title'),'Set manually');
    await page.locator('#package-publisher').fill('Fixture Publisher');
    assert.deepEqual(await page.evaluate(()=>AppWrapUnified.metadataOverrides()),['publisher']);
    await page.evaluate(()=>{AppWrapUnified.restoreMetadataOverrides(['publisher','unsupported']);});
    assert.deepEqual(await page.evaluate(()=>AppWrapUnified.metadataOverrides()),['publisher']);
    await page.evaluate(()=>paths.unshift('C:/Fixtures/Application'));
    await page.locator('#unified-choose-source').click();
    await page.waitForFunction(()=>document.querySelector('#unified-source-status').textContent.startsWith('Source inspection refreshed'));
    assert.equal(await page.locator('#package-publisher').inputValue(),'Fixture Publisher');
    assert.deepEqual(JSON.parse(await page.locator('#manifest-editor').inputValue()).install.architectures,['arm64']);
    await page.locator('#unified-advanced > summary').click();
    await page.locator('#output-mode-paf').click();
    assert.equal(await page.locator('#disclosure-options').getAttribute('hidden'),'');
    assert.equal(await page.locator('#signing-details').getAttribute('hidden'),'');
    await page.locator('#unified-advanced > summary').click();
    await page.locator('#disclosure-portableapps > summary').click();
    await page.locator('#paf-folder').fill('C:/PortableFixture');
    assert.equal(await page.locator('#unified-source-path').textContent(),'C:/PortableFixture');
    await page.locator('#unified-advanced > summary').click();
    await page.evaluate(()=>paths.unshift('C:/PortableFixtureReady'));
    await page.locator('#unified-choose-source').click();
    await page.waitForFunction(()=>document.querySelector('#unified-source-status').textContent.includes('Windows source folder was not changed'));
    assert.equal(await page.locator('#unified-source-path').textContent(),'C:/PortableFixtureReady');
    assert.equal(await page.locator('#package-publisher').inputValue(),'Fixture Publisher');
    assert.match(await page.locator('#source-root').inputValue(),/Fixtures.Application$/);
    await page.locator('#output-mode-both').click();
    assert.equal(await page.locator('#disclosure-options').getAttribute('hidden'),null);
    await page.locator('#unified-choose-output').click();
    assert.match(await page.locator('#paf-output').inputValue(),/Fixture-Tool-2\.0\.0\.17\.paf\.exe$/);
    assert.match(await page.locator('#output-path').inputValue(),/Fixture-Tool-2\.0\.0\.17-Setup\.exe$/);
    await page.locator('#output-mode-setup').click();
    assert.equal(await page.locator('#paf-folder').inputValue(),'C:/PortableFixtureReady');
    assert.match(await page.locator('#unified-source-path').textContent(),/Fixtures.Application$/);
    await page.locator('#output-build-button').click();
    await page.waitForFunction(()=>document.activeElement?.id==='signing-key');
    assert.equal(await page.evaluate(()=>calls.some(([c])=>c==='compile_package')),false);
    await page.getByRole('button',{name:'Generate Key',exact:true}).click();
    await page.waitForFunction(()=>document.querySelector('#signing-key').value.endsWith('appwrap.key'));
    await page.locator('#unified-advanced > summary').click();
    const button=page.locator('#output-build-button');
    const initial=await button.boundingBox();
    assert.ok(initial && initial.x >= 0 && initial.y + initial.height <= height);
    if(evidence) await page.screenshot({path:path.join(evidence,`workspace-${width}.png`)});
    await button.click();
    await page.waitForFunction(()=>document.querySelector('#unified-build-outcome').dataset.status==='success');
    const captured = await page.evaluate(()=>calls.filter(([command])=>command==='analyze_package'||command==='compile_package').slice(-2));
    assert.deepEqual(captured[0][1].request,captured[1][1].request);
    assert.deepEqual(JSON.parse(captured[1][1].request.manifestText).install.architectures,['arm64']);
    assert.equal(JSON.parse(captured[1][1].request.manifestText).package.version,'2.0.0.17');
    await page.evaluate(()=>{globalThis.failBuild=true;});
    await button.click();
    await page.waitForFunction(()=>document.querySelector('#unified-build-outcome').dataset.status==='failed');
    assert.equal(await page.locator('#unified-retry').isVisible(),true);
    assert.equal(await page.locator('#unified-build-message').textContent(),'Fixture output is locked. Close the program using the output and retry.');
    assert.equal(await page.locator('#unified-build-message').textContent().then(s=>s.includes('Detailed local log entry')),false);
    await page.evaluate(()=>{globalThis.failBuild=false;globalThis.mockWaitForCancel=true;});
    assert.equal(await page.locator('#unified-cancel-build').isVisible(),false);
    await button.click();
    const cancel = page.locator('#unified-cancel-build');
    await cancel.waitFor();
    assert.equal(await button.getAttribute('data-building'),'');
    const cancelBounds = await cancel.boundingBox();
    assert.ok(cancelBounds && cancelBounds.x >= 0 && cancelBounds.x + cancelBounds.width <= width &&
      cancelBounds.y >= 0 && cancelBounds.y + cancelBounds.height <= height, 'Cancel remains in the viewport when Advanced opens');
    await cancel.click();
    await page.waitForFunction(()=>document.querySelector('#unified-build-message').textContent.startsWith('Cancel requested.'));
    const cancelMatch = await page.evaluate(()=>calls.findLast(([name])=>name==='cancel_studio_build')[1].buildId === globalThis.mockActiveBuild);
    assert.equal(cancelMatch,true);
    assert.equal(await page.locator('#unified-build-outcome').getAttribute('data-status'),'building');
    await page.evaluate(()=>finishMockCancellation());
    await page.waitForFunction(()=>document.querySelector('#unified-build-outcome').dataset.status==='idle');
    assert.match(await page.locator('#unified-build-message').textContent(),/Existing outputs were kept/);
    assert.equal(await page.locator('#unified-cancel-build').isVisible(),false);
    await page.locator('#package-version').fill('1.2.3+build.41');
    assert.equal(await page.evaluate(()=>AppWrapProject.saveAs()),true);
    await page.locator('#package-version').fill('3.0.0');
    assert.equal(await page.evaluate(()=>AppWrapProject.openPath(savedVersionFixture.path)),true);
    assert.equal(await page.locator('#package-version').inputValue(),'1.2.3+build.41');
    await page.evaluate(()=>{globalThis.mockWaitForCancel=false;});
    await button.click();
    await page.waitForFunction(()=>document.querySelector('#unified-build-outcome').dataset.status==='success');
    assert.equal(await page.evaluate(()=>JSON.parse(calls.findLast(([name])=>name==='compile_package')[1].request.manifestText).package.version),'1.2.3+build.41');
    await page.locator('#package-version').fill('1.2.3.4.5');
    const compileCount = await page.evaluate(()=>calls.filter(([name])=>name==='compile_package').length);
    await button.click();
    await page.waitForFunction(()=>document.activeElement?.id==='package-version');
    assert.equal(await page.evaluate(()=>calls.filter(([name])=>name==='compile_package').length),compileCount);
    assert.deepEqual(errors,[]);
    console.log(`PASS unified workspace ${width}×${height} @ ${scale}x`);
    await ctx.close();
  }
} finally {await browser.close();}
