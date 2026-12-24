const fs=require('node:fs'), path=require('node:path'), es=require('esbuild'), sass=require('sass'), yaml=require('js-yaml');
const read=p=>fs.readFileSync(p,'utf8');
const music=process.argv.includes('--music');
const raw='harmony/entry/src/main/resources/rawfile';
const base='upstream/src/js/';
const commit='8a79de5255fb6756f3a1d26579b1e9bc36e0c811';
const defs={G_HAVE_ASSERT:true,G_APP_ENVIRONMENT:'dev',G_CHINA_VERSION:false,G_WEGAME_VERSION:false,G_IS_DEV:true,G_IS_RELEASE:false,G_IS_BROWSER:true,G_IS_STANDALONE:false,G_IS_STEAM_DEMO:false,G_GOG_VERSION:false,G_BUILD_TIME:Date.now(),G_BUILD_COMMIT_HASH:commit.slice(0,8),G_BUILD_VERSION:read('upstream/version').trim(),G_ALL_UI_IMAGES:[]};
const define=Object.fromEntries(Object.entries(defs).map(([k,v])=>[k,JSON.stringify(v)]));
Object.assign(define,{assert:'globalThis.assert',assertAlways:'globalThis.assert',abstract:'globalThis.abstract',global:'globalThis'});
async function main(){
 const {assets,atlases,sfx,uri}=await require('./assets.cjs')(music);
 let css=sass.compile('upstream/src/css/main.scss',{style:'compressed',logger:sass.Logger.silent}).css;
 const opt=require('./optimize.cjs');
 for(const [,file] of css.matchAll(/\b(?:resolve|inline)\(([^)]+)\)/g)){
    const p=file.replace(/['"]/g,'');
    const f=p.startsWith('res/')?p:'res/ui/'+p;
    assets[f]??=await opt(f,uri);
 }
 css=css.replace(/\b(?:resolve|inline)\(([^)]+)\)/g,(_,p)=>{
    p=p.replace(/['"]/g,'');
    const f=p.startsWith('res/')?p:'res/ui/'+p;
    if(!fs.existsSync('upstream/'+f))throw Error('Missing UI file '+f);
    assets[f]??=uri('upstream/'+f);
    return 'url("'+assets[f]+'")';
 });
 const plugin={name:'phone',setup(b){
    b.onResolve({filter:/built-temp\//},args=>({path:path.basename(args.path),namespace:'data'}));
    b.onLoad({filter:/.*/,namespace:'data'},args=>({loader:'json',contents:JSON.stringify(args.path==='sfx.json'?sfx:opt.translation(args.path))}));
    b.onResolve({filter:/config\.local$/},()=>({path:path.resolve(base+'core/config.local.template.js')}));
    b.onLoad({filter:/upstream[\\/]src[\\/]js[\\/].*\.js$/},async args=>{
      const f=path.relative(base,args.path).replaceAll('\\','/');
      let s=read(args.path).replace(/\/\* typehints:start \*\/[\s\S]*?\/\* typehints:end \*\//g,'');
      if(f.endsWith('.worker.js') && b.initialOptions.entryPoints[0]!==args.path){
        const code=await bundle(args.path);
        s='export default class extends Worker {constructor(){super(URL.createObjectURL(new Blob(['+JSON.stringify(code)+'],{type:"text/javascript"})))}}';
      }
      if(f==='core/atlas_definitions.js')s=s.split('export const atlasFiles')[0]+'export const atlasFiles='+JSON.stringify(atlases)+'.map(d=>new AtlasDefinition(d));';
      if(f==='languages.js')s=s.split('"zh-TW":')[0]+'};';
      if(f==='core/cachebust.js')s='export function cachebust(p){return window.phoneAssets[p]||p}';
      if(f==='core/background_resources_loader.js')s=s.replace('css: ["async-resources.css"]','css: []').replace('preloadWithProgress(src, progressHandler) {','preloadWithProgress(src, progressHandler) { if(window.phoneAssets[src]) {progressHandler(1);return Promise.resolve(cachebust(src))}');
      if(f==='core/config.js')s=s.replace('SUPPORT_TOUCH = false','SUPPORT_TOUCH = true').replace(/const IS_MOBILE = .+;/,'const IS_MOBILE = true;');
      if(f==='application.js')s=s.replace('else if (IS_MOBILE)', 'else if (false)');
      if(f==='platform/browser/wrapper.js')s=s.replace(/if \(IS_MOBILE\) \{\s*return 1;\s*\}/,'');
      if(f==='game/component_registry.js')s=s.replace(/require\.context\(.+\.keys\(\)\.length/,String(fs.readdirSync(base+'game/components').filter(p=>p.endsWith('.js')).length));
      if(f==='mods/modloader.js')s=s.replace('async initMods() {','async initMods() { this.initialized=true; return;');
      if(f==='states/preload.js')s=s.replace('const language = autoDetectLanguageId();','const language = "zh-CN";').replace('async fetchDiscounts() {','async fetchDiscounts() { return;');
      if(f==='states/main_menu.js')s=s.replace('fetchPlayerCount() {','fetchPlayerCount() { return;');
      if(f==='game/modes/levels.js')s=s.replace('return WEB_DEMO_LEVELS(app);','return STANDALONE_LEVELS();');
      if(f==='game/modes/regular.js')s=s.replace(/get difficultyMultiplicator\(\) \{[\s\S]*?\n    \}/,'get difficultyMultiplicator() {\n        return 1;\n    }');
      if(f==='core/restriction_manager.js')s=s.replace('typeof window !== "undefined" && window.location.search.indexOf("demo") >= 0','false');
      if(f==='core/utils.js')s=s.replaceAll('return "logo_demo.png";','return "logo.png";');
      if(f==='platform/browser/sound.js' && !music)s=s.replace(/(class MusicInstance extends[\s\S]*?\n    load\(\) \{)/,'$1 return Promise.resolve();');
      if(f==='platform/browser/game_analytics.js')s=s.replace('initialize() {','initialize() {return Promise.resolve();');
      if(f==='main.js')s=s.replace('app.boot();','window.phoneApp=app; app.boot();');
      if(f==='game/camera.js')s=s.replaceAll('const touch = event.touches[0];','const touch = event.touches[0]; this.root.app.mousePosition=new Vector(touch.clientX,touch.clientY);').replace('this.combinedSingleTouchStartHandler(touch.clientX, touch.clientY);','if(window.phoneErase){this.downPreHandler.dispatch(this.root.app.mousePosition,enumMouseButton.right)}else this.combinedSingleTouchStartHandler(touch.clientX, touch.clientY);');
      return {contents:s,loader:'js'};
    });
 }};
 async function bundle(entry){
   const r=await es.build({entryPoints:[entry],write:false,alias:{crypto:path.resolve('random.js')},bundle:true,format:'iife',target:'chrome95',keepNames:true,minify:true,define,plugins:[plugin],logLimit:8,logLevel:'error'});
   return r.outputFiles[0].text;
 }
 const code=await bundle(path.resolve(base+'main.js'));
 const style=read('upstream/gulp/preloader/preloader.css')+'@font-face{font-family:GameFont;src:url("'+assets['res/fonts/GameFont.woff2']+'")}'+css+read('phone.css');
 for(const k of Object.keys(assets))if(css.includes(assets[k])||k.endsWith('.woff2'))delete assets[k];
 const js='window.phoneAssets='+JSON.stringify(assets)+';\n'+read('phone.js')+'\n'+code;
 const html='<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no,viewport-fit=cover"><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; img-src data: blob:; style-src \'unsafe-inline\'; font-src data:; script-src \'unsafe-inline\' \'unsafe-eval\'; worker-src blob:; media-src data: blob:; connect-src data: blob:"><title>异形工厂 · 触控版</title><style>'+style+'</style></head><body oncontextmenu="return false">'+read('upstream/gulp/preloader/preloader.html')+'<script>'+js.replace(/<\/script/gi,'<\\/script')+'</script></body></html>';
 fs.mkdirSync(raw,{recursive:true});
 fs.writeFileSync(raw+'/index.html',html);
 console.log(raw, (Buffer.byteLength(html)/1048576).toFixed(2),'MiB');
}
main().catch(e=>{console.error(e.message.slice(0,1100));process.exitCode=1});
