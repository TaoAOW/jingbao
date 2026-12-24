const fs=require('node:fs'),sharp=require('sharp');
module.exports=async function(p,uri){
 const input='upstream/'+p;
 if(!p.endsWith('.png') || fs.statSync(input).size<12000)return uri(input);
 const out='.cache/web/'+p.replaceAll('/','_')+'.webp';
 if(!fs.existsSync(out))await sharp(input).resize({width:480,withoutEnlargement:true}).webp({quality:83,effort:3}).toFile(out);
 return uri(out);
};
module.exports.translation=file=>{
 const data=require('js-yaml').safeLoad(fs.readFileSync('upstream/translations/'+file.replace('.json','.yaml'),'utf8'));
 if(file==='base-zh-CN.json'){
  data.mainMenu.noActiveSavegames='点「开始游戏」建造第一座工厂。进度保存在本机。';
  Object.assign(data.ingame.interactiveTutorial.hints,{
   '1_1_extractor':'点下方的<strong>开采器</strong>，再点地图上的<strong>圆形</strong>。',
   '1_2_conveyor':'选中<strong>传送带</strong>，从出料口拖到中心。点<strong>旋转</strong>改变方向。',
   '1_3_expand':'多放几台<strong>开采器</strong>加快交付。点<strong>取消</strong>后可拖动地图。'
  });
 }
 return data;
};
