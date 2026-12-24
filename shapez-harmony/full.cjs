const assert=require('node:assert/strict');
const tap=selector=>p.locator(selector).first().tap({timeout:2300});
const logo=await p.evaluate(()=>{
 const img=document.querySelector('.logo img');
 return {src:img?.getAttribute('src')||'',full:img?.getAttribute('src')===phoneAssets['res/logo.png'],demo:img?.getAttribute('src')===phoneAssets['res/logo_demo.png']};
});
assert.equal(logo.full,true,'main menu should use the full-version logo');
assert.equal(logo.demo,false);
await tap('.playButton');await sleep(2200);
const game=await p.evaluate(()=>{
 const root=phoneApp.stateMgr.currentState.core.root;
 const levels=root.gameMode.getLevelDefinitions();
 const upgrades=root.gameMode.getUpgrades();
 return {
  levels:levels.length,
  first:levels[0].required,
  last:levels[levels.length-1].reward,
  freeplay:root.gameMode.getIsFreeplayAvailable(),
  limited:root.app.restrictionMgr.isLimitedVersion(),
  difficulty:root.gameMode.difficultyMultiplicator,
  upgradeTiers:Object.fromEntries(Object.entries(upgrades).map(([k,v])=>[k,v.length])),
  blueprints:root.hubGoals.isRewardUnlocked('reward_blueprints'),
  err:window.APP_ERROR_OCCURED,
 };
});
console.log('full game',game);
assert.equal(game.levels,26,'full campaign should expose all 26 levels');
assert.equal(game.first,30,'full campaign should use standalone balance');
assert.equal(game.last,'reward_freeplay');
assert.equal(game.freeplay,true);
assert.equal(game.limited,false);
assert.equal(game.difficulty,1);
assert.ok(game.upgradeTiers.belt>100&&game.upgradeTiers.miner>100,'full upgrades should include endgame tiers');
assert.ok(!game.err);
