const fs=require('node:fs'),os=require('node:os'),http=require('node:http'),crypto=require('node:crypto'),qr=require('qrcode');
process.chdir(__dirname);
const interfaces=Object.entries(os.networkInterfaces()).flatMap(([name,list])=>list.map(x=>({...x,name})));
const net=interfaces.filter(n=>n.family==='IPv4'&&!n.internal&&/^(192\.168\.|10\.|172\.(1[6-9]|2\d|3[01])\.)/.test(n.address)&&!/virtual|WSL|vethernet|vpn|docker|vmware/i.test(n.name))
.sort((a,b)=>Number(/wlan|wi-fi|无线/i.test(b.name))-Number(/wlan|wi-fi|无线/i.test(a.name)))[0];
if(!net)throw Error('请先连接与手机相同的局域网');
const port=17643;
const page=fs.readFileSync('harmony/entry/src/main/resources/rawfile/index.html');
fs.mkdirSync('.cache',{recursive:true});
const tokenFile='.cache/lan-id';
if(!fs.existsSync(tokenFile))fs.writeFileSync(tokenFile,crypto.randomBytes(16).toString('hex'));
const route='/'+fs.readFileSync(tokenFile,'utf8').trim()+'/';
const url='http://'+net.address+':'+port+route;
function addr(s){return s.split('.').reduce((a,n)=>(a<<8)+Number(n),0)}
function display(){
 console.log('手机和电脑连同一个 Wi-Fi，用手机浏览器扫码，横屏游玩。');
 console.log(url);
 qr.toString(url,{type:'terminal',small:true},(err,code)=>console.log(code));
 qr.toFile('手机扫码.png',url,{width:360,margin:3});
}
const server=http.createServer((req,res)=>{
 const ip=req.socket.remoteAddress;
 if(((addr(ip)^addr(net.address))&addr(net.netmask))!==0||!['HEAD','GET'].includes(req.method)||![route,route+'shapez.html'].includes(req.url)){
   res.writeHead(404);res.end();return;
 }
 res.setHeader('Content-Type','text/html; charset=utf-8');
 res.setHeader('Content-Length',page.length);
 res.setHeader('Cache-Control','no-cache');
 res.setHeader('Referrer-Policy','no-referrer');
 res.setHeader('X-Frame-Options','DENY');
 if(req.url.endsWith('.html'))res.setHeader('Content-Disposition','attachment; filename="shapez.html"');
 res.end(page);
});
server.on('error',e=>{
 if(e.code!=='EADDRINUSE')throw e;
 http.get(url,res=>{res.resume();if(res.statusCode===200&&+res.headers['content-length']===page.length)display();else console.error('端口已被占用，请先关闭原来的服务。')});
});
server.listen(port,net.address,()=>{
 display();
 console.log('仅限本地网络。关闭此窗口可停止服务。');
 if(process.argv.includes('--temporary'))setTimeout(()=>server.close(),3600000).unref();
});
