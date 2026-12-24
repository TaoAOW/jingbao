(()=>{
 const key=(code,name)=>['keydown','keyup'].forEach(type=>window.dispatchEvent(new KeyboardEvent(type,{keyCode:code,which:code,key:name,bubbles:true,cancelable:true})));
 const state=()=>window.phoneApp?.stateMgr?.currentState;
 const cancel=()=>key(27,'Escape');
  const root=()=>state()?.core?.root;
  const placer=()=>root()?.hud?.parts?.buildingPlacer;
  const placing=()=>!!placer()?.currentMetaBuilding?.get?.();
  const dockPreview=()=>{
   const r=root(),p=placer();
   if(!r||!p||!p.currentMetaBuilding.get())return;
   const bar=document.querySelector('.ingame_buildingsToolbar');
   if(!bar)return;
   const rect=bar.getBoundingClientRect();
   if(rect.width<=0||rect.height<=0)return;
   const zoom=r.camera.zoomLevel||1;
   let size=1;
   try{const d=p.currentMetaBuilding.get().getDimensions(p.currentVariant.get());size=Math.max(d.x,d.y);}catch(e){}
   const y=Math.max(56,rect.top-Math.max(24,size*16*zoom+10)-32*zoom);
   const x=rect.left+rect.width/2;
   if(r.app.mousePosition){r.app.mousePosition.x=x;r.app.mousePosition.y=y;}
   else{const v=r.camera.worldToScreen(r.camera.center);v.x=x;v.y=y;r.app.mousePosition=v;}
  };
  const dockSoon=()=>requestAnimationFrame(dockPreview);
  let hookedRoot=null;
  function hookPlacement(){
   const r=root();
   if(!r?.hud?.parts?.buildingPlacer||r===hookedRoot)return;
   hookedRoot=r;
   r.hud.signals.selectedPlacementBuildingChanged.add(syncZones);
   syncZones(placer().currentMetaBuilding.get());
   placer()?.signals?.variantChanged?.add(()=>{if(placing())dockSoon();});
  }
  ['mousemove','mouseover','mouseout'].forEach(type=>window.addEventListener(type,e=>{
   if(!placing())return;
   const t=e.target;
   if(t && t.closest && t.closest('#touchTools,#bpTools,#phoneDemolish,.ingame_buildingsToolbar,.ingame_HUD_PlacerVariants,.modalDialogParent'))e.stopImmediatePropagation();
  },true));
  function button(parent,label,action){
  const b=document.createElement('button');
  b.textContent=label;b.className='touchAction';b.type='button';
  b.addEventListener('click',e=>{e.preventDefault();action(b)});
  parent.append(b);return b;
 }
  const controls=document.createElement('nav');controls.id='touchTools';controls.hidden=true;
  controls.setAttribute('aria-label','建筑操作');
  function zone(name,label,path,run){
    const b=button(controls,label,()=>{if(placing())run()});
    b.dataset.action=name;
    b.insertAdjacentHTML('afterbegin','<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="'+path+'"/></svg>');
    return b;
  }
  zone('cancel','取消','M6 6L18 18M6 18L18 6',cancel);
  zone('rotate','旋转','M20 10a8 8 0 1 0-2 8M20 4v6h-6',()=>{key(82,'r');dockSoon()});
  const switchZone=zone('variant','切换','M3 8h17l-4-4M21 16H4l4 4',()=>{key(84,'t');dockSoon()});
  function syncZones(building){
    controls.hidden=!building;
    if(!building)return;
    erase(false);showPanel('');
    if(selecting)toggleSelect(false);
    switchZone.disabled=building.getAvailableVariants(root()).length<2;
    dockSoon();
  }
  function erase(active){
    window.phoneErase=active;
    del.setAttribute('aria-pressed',String(active));
    del.textContent=active?'退出拆除':'拆除';
  }
  const del=button(document.createDocumentFragment(),'拆除',()=>{
    if(selecting)toggleSelect(false);
    showPanel('');
    if(!window.phoneErase && (placing()||root()?.hud?.parts?.blueprintPlacer?.currentBlueprint.get()||root()?.hud?.parts?.massSelector?.selectedUids.size))cancel();
    erase(!window.phoneErase);
  });
  del.id='phoneDemolish';
  document.addEventListener('touchstart',e=>{if(e.target.closest('.building'))erase(false)},true);
 const bpTools=document.createElement('nav');bpTools.id='bpTools';
 const bp=button(bpTools,'蓝图',()=>{if(selecting)toggleSelect(false);showPanel('bp')});
 bp.setAttribute('aria-controls','bpPanel');

 let selecting=false;
 const toggleSelect=active=>{
   selecting=active;
   selectBtn.setAttribute('aria-pressed',String(active));
   window.dispatchEvent(new KeyboardEvent(active?'keydown':'keyup',{keyCode:17,which:17,ctrlKey:active,key:'Control',bubbles:true}));
 };
 const panel=document.createElement('div');panel.id='bpPanel';panel.hidden=true;bpTools.append(panel);

 const selectBtn=button(panel,'框选',()=>{
   erase(false);
   if(placing()||root()?.hud.parts.blueprintPlacer?.currentBlueprint.get())cancel();
   toggleSelect(!selecting);
 });
 const action=(k,n)=>{erase(false);toggleSelect(false);key(k,n)};
 const copy=button(panel,'复制',()=>action(67,'c'));
 const cut=button(panel,'剪切',()=>action(88,'x'));
 const paste=button(panel,'粘贴',()=>action(86,'v'));
 const rotate=button(panel,'旋转',()=>action(82,'r'));
 button(panel,'取消',()=>{erase(false);toggleSelect(false);cancel()});
 function refreshPanel(){
   if(panel.hidden)return;
   const parts=root()?.hud?.parts, n=parts?.massSelector?.selectedUids.size||0;
   const p=parts?.blueprintPlacer, current=p?.currentBlueprint.get();
   layer.hidden=!root()?.hubGoals?.isRewardUnlocked('reward_wires_painter_and_levers');
   copy.disabled=cut.disabled=!n;
   rotate.disabled=!current;paste.disabled=!p?.lastBlueprintUsed;
   const status=selecting?'拖动框选':current?'消耗 '+current.getCost():n?'已选 '+n:'';
   if(status){if(bp.dataset.status!==status)bp.dataset.status=status}
   else delete bp.dataset.status;
 }
 function showPanel(which){
   panel.hidden=which!=='bp'||!panel.hidden;

   bp.setAttribute('aria-expanded',String(!panel.hidden));
   if(!panel.hidden)erase(false);else delete bp.dataset.status;
   refreshPanel();
 }
 setInterval(()=>{if(document.body.id==='state_InGameState'){hookPlacement();refreshPanel()}},200);

 const layer=button(panel,'图层',()=>{toggleSelect(false);key(69,'e');showPanel('')});
 layer.hidden=true;
 document.addEventListener('touchend',e=>{if(selecting && e.target.id==='ingame_Canvas')toggleSelect(false)},true);
 window.addEventListener('blur',()=>{if(selecting)toggleSelect(false)});
 const save=()=>{const s=state();if(s?.core?.root?.gameInitialized && s.doSave)s.doSave().catch(console.error)};
 document.addEventListener('visibilitychange',()=>{if(document.hidden)save()});
 window.addEventListener('pagehide',save);
 window.phoneBack=()=>{if(document.body.id==='state_MainMenuState')return;erase(false);cancel()};
 const menu=document.createElement('div');menu.id='touchMenu';
 menu.innerHTML='<span>单指拖动地图　双指缩放　选中传送带后拖动铺设</span>';
 if(document.fullscreenEnabled)button(menu,'全屏',async b=>{
   try{if(document.fullscreenElement)await document.exitFullscreen();else {await document.documentElement.requestFullscreen();await screen.orientation?.lock?.('landscape').catch(()=>{})}}catch{b.textContent='请横屏'}
 });
 document.addEventListener('fullscreenchange',()=>{const b=menu.querySelector('button');if(b)b.textContent=document.fullscreenElement?'退出全屏':'全屏'});
  function mount(){controls.hidden=true;showPanel('');if(selecting)toggleSelect(false);
    erase(false);
    if(document.body.id==='state_InGameState')document.body.append(controls,bpTools,del);
    hookPlacement();
    if(document.body.id==='state_InGameState' && (!root()||root()!==hookedRoot))setTimeout(hookPlacement,80);
    if(document.body.id!=='state_InGameState'){hookedRoot=null;controls.remove();bpTools.remove();del.remove()}
    if(document.body.id==='state_MainMenuState'){document.body.append(menu);}
  }
 new MutationObserver(mount).observe(document.body,{attributes:true,attributeFilter:['id']});
})();
