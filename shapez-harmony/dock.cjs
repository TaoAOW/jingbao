const assert=require('node:assert/strict');
const tap=selector=>p.locator(selector).first().tap({timeout:2300});
const info=()=>p.evaluate(()=>{
 const root=phoneApp.stateMgr.currentState.core?.root;
 const placer=root?.hud.parts.buildingPlacer;
 const bar=document.querySelector('.ingame_buildingsToolbar')?.getBoundingClientRect();
 const tools=document.querySelector('#touchTools')?.getBoundingClientRect();
 const mp=root?.app.mousePosition;
 return {
  mouse:mp?{x:mp.x,y:mp.y}:null,
  building:placer?.currentMetaBuilding?.get?.()?.id??null,
  rotation:placer?.currentBaseRotation,
  zoom:root?.camera.zoomLevel??1,
  viewportWidth:innerWidth,
  bar:bar?{left:bar.left,top:bar.top,right:bar.right,width:bar.width}:null,
  tools:tools?{left:tools.left,top:tools.top,right:tools.right,bottom:tools.bottom}:null,
 };
});
await tap('.playButton');await sleep(2200);
await tap('[data-id="miner"] .icon');await sleep(260);
const selected=await info();
assert.equal(selected.building,'miner');
assert.ok(selected.mouse,'placement preview should have a pointer position after selecting a building');
const dockX=selected.bar.left+selected.bar.width/2;
assert.ok(Math.abs(selected.mouse.x-dockX)<2,'miner preview should dock at toolbar center');
assert.ok(selected.mouse.y<selected.bar.top-16,'miner preview should sit above the toolbar');
const lift=selected.bar.top-selected.mouse.y;
const expectedLift=Math.max(24,16*selected.zoom+10)+32*selected.zoom;
assert.ok(Math.abs(lift-expectedLift)<2,'miner preview should sit one grid cell higher than its base dock');
assert.ok(selected.tools.left>selected.viewportWidth*0.7 && selected.tools.right<=selected.viewportWidth);
await tap('#touchTools [data-action=rotate]');await sleep(260);
const rotated=await info();
assert.equal(rotated.rotation,90);
assert.ok(Math.abs(rotated.mouse.x-selected.mouse.x)<1&&Math.abs(rotated.mouse.y-selected.mouse.y)<1,'rotate should keep the preview docked');
assert.ok(rotated.mouse.x<rotated.tools.left||rotated.mouse.y>rotated.tools.bottom,'rotate should not put the preview under the rotate UI');
if(await p.locator('[data-action=variant]').isEnabled())await tap('[data-action=variant]');await sleep(260);
const switched=await info();
assert.ok(Math.abs(switched.mouse.x-selected.mouse.x)<1&&Math.abs(switched.mouse.y-selected.mouse.y)<1,'switch should keep the preview docked');
await p.touchscreen.tap(400,250);await sleep(350);
const placed=await info();
assert.ok(placed.mouse&&Math.abs(placed.mouse.x-400)<2&&Math.abs(placed.mouse.y-250)<2,'touching the map should move the preview to the finger');
console.log('dock ok',selected.mouse,rotated.mouse,placed.mouse);
