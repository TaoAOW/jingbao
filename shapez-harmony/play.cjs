await p.getByText('开始游戏',{exact:true}).first().tap({timeout:2200});await sleep(3000);await snap('game');
console.log(await p.evaluate(()=>[Object.keys(phoneApp.stateMgr.currentState.core?.root||{}),document.querySelector('canvas')?.outerHTML.slice(0,200)]));
