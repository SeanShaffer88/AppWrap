// AppWrap-only browser measurement with native calls stubbed.
import {createRequire} from 'node:module';
import {readFile} from 'node:fs/promises';
import path from 'node:path';
const require=createRequire(import.meta.url);
const {chromium}=require(process.env.APPWRAP_PLAYWRIGHT);
const roots=process.argv.slice(2);
const browser=await chromium.launch({executablePath:process.env.APPWRAP_CHROMIUM,headless:true,args:['--disable-component-update','--disable-background-networking']});
const origin='https://appwrap-control-count.test';
const types={'.html':'text/html','.css':'text/css','.js':'text/javascript','.json':'application/json','.png':'image/png'};
const out=[];
try{
 for(const [i,root] of roots.entries()){
   const c=await browser.newContext({viewport:{width:820,height:600},deviceScaleFactor:1});
   await c.route('**/*',async r=>{
     const u=new URL(r.request().url());
     if(u.origin!==origin)return r.abort();
     const file=path.resolve(root,'.'+decodeURIComponent(u.pathname));
     const rel=path.relative(root,file);
     if(!rel||rel.startsWith('..')||path.isAbsolute(rel))return r.abort();
     try{await r.fulfill({body:await readFile(file),contentType:types[path.extname(file)]||'text/plain'});}catch{await r.abort();}
   });
   await c.addInitScript(()=>{
    globalThis.__TAURI__={event:{listen:async()=>()=>{}},core:{invoke:async(k)=>{
        if(k==='app_mode')return 'compiler';
        if(k==='studio_recovery_status')return {drafts:[],unreadableDrafts:[],interruptedBuilds:[]};
        if(k==='studio_environment')return {defaultSigningKey:''};
        if(k==='system_appearance')return {};
        if(k==='recommendations')return [];
        return null;
    }}};
   });
   const pg=await c.newPage();
   await pg.goto(origin+'/index.html');
   const selector=i===0?'.wizard-nav':'#unified-workspace';
   await pg.locator(selector).waitFor({timeout:10000});
   const result=await pg.evaluate((isBefore)=>{
     const visible=e=>{
       if(e.disabled||e.getAttribute('aria-disabled')==='true'||e.closest('[hidden], [aria-hidden="true"]'))return false;
       for(let n=e.parentElement;n;n=n.parentElement){
         if(n.tagName==='DETAILS'&&!n.open&&!n.querySelector(':scope > summary')?.contains(e))return false;
       }
       if(!e.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}))return false;
       const r=e.getBoundingClientRect();
       return r.width>2&&r.height>2&&r.bottom>0&&r.top<innerHeight&&r.right>0&&r.left<innerWidth&&getComputedStyle(e).visibility==='visible';
     };
     const controls=[...document.querySelectorAll('#main-content button,#main-content input,#main-content select,#main-content textarea,#main-content summary,.output-bar button,.wizard-footer button')].filter(visible);
     return {mode:isBefore?'legacy default':'unified default',viewport:[innerWidth,innerHeight],count:controls.length,
       labels:controls.map(e=>(e.getAttribute('aria-label')||e.innerText||e.labels?.[0]?.innerText||e.getAttribute('title')||e.id).trim().replace(/\s+/g,' ')).filter(Boolean)};
   },i===0);
   out.push(result);await c.close();
 }
 console.log(JSON.stringify(out,null,2));
}finally{await browser.close();}