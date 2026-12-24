const {chromium}=require("playwright-core"),path=require("path");
const {pathToFileURL}=require('url');
(async()=>{
 const browser=await chromium.launch({channel:"msedge",headless:true});
 try{
 const p=await browser.newPage({viewport:{width:840,height:390},hasTouch:true,isMobile:true,deviceScaleFactor:1,locale:'zh-CN'});
 p.on('pageerror',e=>console.log('page',String(e.stack).slice(0,520)));
 p.on('console',m=>{if(['error','warning'].includes(m.type())||process.env.LOG)console.log(m.text().slice(0,180))});
 p.on('dialog',d=>d.dismiss());
 const sleep=t=>p.waitForTimeout(t);
 const snap=async n=>{console.log(await p.evaluate(()=>[document.body.id,document.body.innerText.slice(0,320)]));await p.screenshot({path:'.cache/'+n+'.png'})};
 await p.goto(process.env.TEST_URL||pathToFileURL(path.resolve('harmony/entry/src/main/resources/rawfile/index.html')).href);
 await sleep(1900);
 await snap('menu');
 if(process.argv[2])await eval('(async()=>{'+require('fs').readFileSync(process.argv[2],'utf8')+'})()');
 }finally{await browser.close()}
})().catch(e=>{console.error(e.message.slice(0,650));process.exitCode=1});
