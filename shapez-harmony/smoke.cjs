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
await touch('Start',[338,276]);for(let i=1;i<=6;i++){await touch('Move',[338+i*32,276]);await sleep(60)}
await touch('End');await sleep(250);
const belts=await stats();console.log('belt',belts);await snap('belt');
await tap('#phoneDemolish');await sleep(250);await point(431,276);const after=await stats();console.log('delete',after);await snap('delete');
await tap('#phoneDemolish');await sleep(120);
await touch('Start',[347,180],[493,180]);await touch('Move',[305,180],[535,180]);await touch('End');await sleep(350);console.log('pinch',await stats());
await tap('#ingame_HUD_GameMenu .save');await sleep(1100);
await p.reload();await sleep(1600);await snap('saved');
await tap('.continueButton');await sleep(2250);const resumed=await stats();console.log('resume',resumed);
assert.equal(after.total,resumed.total);
assert.equal(after.total,belts.total-1);
assert.ok(belts.total>=initial.total+6);assert.ok(!resumed.err);
