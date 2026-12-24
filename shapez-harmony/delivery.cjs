const assert=require('node:assert/strict');
const tap=selector=>p.locator(selector).first().tap({timeout:2300});
const stats=()=>p.evaluate(()=>{
 const root=phoneApp.stateMgr.currentState.core?.root;
 return {total:root?.entityMgr.entities.length,zoom:root?.camera.zoomLevel,select:document.querySelector('.building.selected')?.dataset.id,err:window.APP_ERROR_OCCURED};
});
await tap('.playButton');await sleep(2200);
const initial=await stats();console.log('start',initial);
const cdp=await p.context().newCDPSession(p);
const touch=(type,...coords)=>cdp.send('Input.dispatchTouchEvent',{type:'touch'+type,touchPoints:coords.map(([x,y],id)=>({x,y,id}))});
const point=async (x,y)=>{await p.touchscreen.tap(x,y);await sleep(300)};
await tap('[data-id="miner"] .icon');await sleep(230);console.log('selected',await stats());
await tap('#touchTools [data-action=rotate]');await sleep(160);
await point(306,276);console.log('miner',await stats());await snap('placed');
await tap('[data-id="belt"] .icon');await sleep(200);
await touch('Start',[338,276]);for(let i=1;i<=7;i++){await touch('Move',[338+i*32,276]);await sleep(60)}
await touch('Move',[562,244]);await sleep(90);await touch('Move',[562,212]);await sleep(90);await touch('End');await sleep(250);
await tap('#touchTools [data-action=cancel]');await sleep(400);await snap('line');await sleep(9200);await snap('delivered');
console.log(await p.evaluate(()=>phoneApp.stateMgr.currentState.core.root.hubGoals.storedShapes));
