const fs = require('node:fs'), path = require('node:path'), sharp = require('sharp');
const {execFileSync} = require('node:child_process');
const {MaxRectsPacker} = require('maxrects-packer');
const files = dir => fs.readdirSync(dir,{recursive:true}).map(p=>p.replaceAll('\\','/')).sort();
const cache = '.cache/web';
fs.mkdirSync(cache,{recursive:true});
const mime = {png:'image/png',jpg:'image/jpeg',svg:'image/svg+xml',gif:'image/gif',webp:'image/webp',webm:'video/webm',woff2:'font/woff2',mp3:'audio/mpeg'};
const uri = file => 'data:'+mime[path.extname(file).slice(1)]+';base64,'+fs.readFileSync(file,'base64');
async function atlas(){
 const src='upstream/res_raw/';
 const framesets=[];
 for(const scale of [0.25,0.5,0.75]){
   const packer=new MaxRectsPacker(2048,2048,3,{smart:true,pot:false,allowRotation:false});
   const rects=[];
   for (const file of files(src+'sprites').filter(f=>f.endsWith('.png'))){
     const {width,height}=await sharp(src+'sprites/'+file).metadata();
     rects.push({name:'sprites/'+file,width:Math.round(width*scale),height:Math.round(height*scale)});
   }
   packer.addArray(rects);
   for(const [i,bin] of packer.bins.entries()){
     const image='atlas'+i+'_'+({0.25:'lq',0.5:'mq',0.75:'hq'})[scale]+'.png';
     const frames={}, parts=[];
     for(const {name,x,y,width:w,height:h} of bin.rects){
       frames[name]={frame:{x,y,w,h},spriteSourceSize:{x:0,y:0,w,h},sourceSize:{w,h},rotated:false,trimmed:false};
       parts.push({input:await sharp(src+name).resize(w,h,{fit:'fill'}).png().toBuffer(),left:x,top:y});
     }
     await sharp({create:{width:bin.width,height:bin.height,channels:4,background:'#00000000'}}).composite(parts).png().toFile(cache+'/'+image);
     framesets.push({frames,meta:{image,scale:String(scale),size:{w:bin.width,h:bin.height}}});
   }
 }
 fs.writeFileSync(cache+'/atlas.json',JSON.stringify(framesets));
}
function sfx(){
 const root='upstream/res_raw/sounds/sfx/', sprite={},chunks=[];
 let pos=0;
 const run = args=>execFileSync('ffmpeg',['-loglevel','error','-y',...args],{windowsHide:true,maxBuffer:1024*1024*50});
 for(const f of files(root).filter(f=>f.endsWith('.wav'))){
   const buf=run(['-i',root+f,'-ar','44100','-ac','1','-f','s16le','pipe:1']);
   sprite[f.slice(0,-4)]=[pos/88.2,buf.length/88.2];
   const gap=Buffer.alloc(17640);
   pos+=buf.length+gap.length; chunks.push(buf,gap);
 }
 fs.writeFileSync(cache+'/fx.pcm',Buffer.concat(chunks));
 run(['-f','s16le','-ar','44100','-ac','1','-i',cache+'/fx.pcm','-b:a','96k',cache+'/sfx.mp3']);
 fs.writeFileSync(cache+'/sfx.json',JSON.stringify({sprite}));
}
module.exports=async music=>{
 if(!fs.existsSync(cache+'/atlas.json'))await atlas();
 if(!fs.existsSync(cache+'/sfx.json'))sfx();
 const atlases=JSON.parse(fs.readFileSync(cache+'/atlas.json'));
 const assets={'res/sounds/sfx.mp3':uri(cache+'/sfx.mp3')};
 for (const {meta} of atlases) {
    const out=cache+'/'+meta.image+'.webp';
    if(!fs.existsSync(out))await sharp(cache+'/'+meta.image).webp({quality:92}).toFile(out);
    assets['res/'+meta.image]=uri(out);
 }
 if(music)assets['res/sounds/music/theme-short.mp3']=uri('upstream/res_raw/sounds/music/theme-short.mp3');
 for(const p of ['logo.png','logo_demo.png','logo-tobspr-games.svg','bg_render.webm','fonts/GameFont.woff2', ...files('upstream/res/ui').filter(p=>/^(shapez2|puzzlez)(?:_zh-CN)?\.noinline\.png$/.test(p)).map(p=>'ui/'+p)]){
    assets['res/'+p]=uri('upstream/res/'+p);
 }
 const dir='res/ui/interactive_tutorial.noinline/';
 for(const file of files('upstream/'+dir).filter(p=>p.endsWith('.gif'))){
   const out=cache+'/'+file+'.webp';
   if(!fs.existsSync(out))await sharp('upstream/'+dir+file,{animated:true}).resize({width:240,withoutEnlargement:true}).webp({quality:60,effort:2}).toFile(out);
   assets[dir+file]=uri(out);
 }
 return {assets,atlases,sfx:JSON.parse(fs.readFileSync(cache+'/sfx.json')),uri};
};


