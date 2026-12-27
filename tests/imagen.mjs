// ¿Llega completa la imagen en cualquier resolución? Codifica un patrón con cada GPU y codificador,
// lo decodifica en el mismo motor que usa el visor (Edge) y compara bloques y esquinas.
import {execFileSync,spawn} from 'node:child_process';import {createServer} from 'node:http';import {existsSync,mkdirSync,readFileSync,rmSync} from 'node:fs';import {resolve} from 'node:path';
const D='target/prueba-imagen';rmSync(D,{recursive:true,force:true});mkdirSync(D,{recursive:true});
const out=execFileSync('target/release/examples/patron.exe',[D],{encoding:'utf8',maxBuffer:1e8});
const items=out.trim().split(/\r?\n/).map(l=>{const [i,adapter,encoder,fw,fh,w,h,...e]=l.split('|');return{i:+i,adapter,encoder,fw:+fw,fh:+fh,w:+w,h:+h,err:e.join('|')}});
const page=`<!doctype html><script>
async function test(i,W,H,hw){const b=new Uint8Array(await(await fetch('/'+i)).arrayBuffer()),v=new DataView(b.buffer),fr=[];for(let o=0;o<b.length;){const n=v.getUint32(o,true);fr.push(b.slice(o+4,o+4+n));o+=4+n}
 if(!fr.length)return'sin fotogramas';const d0=fr[0];let codec;for(let i=0;i<d0.length-7;i++)if(!d0[i]&&!d0[i+1]&&d0[i+2]===1&&(d0[i+3]&31)===7){codec='avc1.'+[4,5,6].map(k=>d0[i+k].toString(16).padStart(2,'0')).join('');break}
 const cfg={codec,optimizeForLatency:true,hardwareAcceleration:hw};if(!(await VideoDecoder.isConfigSupported(cfg)).supported)return'no admitido '+codec;
 let last,err;const d=new VideoDecoder({output(f){last?.close();last=f},error(e){err=e}});d.configure(cfg);fr.forEach((x,k)=>d.decode(new EncodedVideoChunk({type:k?'delta':'key',timestamp:k*1000,data:x})));await d.flush().catch(e=>err??=e);if(err||!last)return'ERROR '+err;
 const c=new OffscreenCanvas(last.displayWidth,last.displayHeight),g=c.getContext('2d',{willReadFrequently:true});g.drawImage(last,0,0);const r=[last.displayWidth+'x'+last.displayHeight+' codificado '+last.codedWidth+'x'+last.codedHeight,codec];let bad=[];
 if(c.width!==W||c.height!==H)bad.push('TAMAÑO');const px=(x,y)=>[...g.getImageData(x,y,1,1).data].slice(0,3),col=(x,y)=>[40+x*12,40+y*22,200-x*8];
 for(let y=0;y<9;y++)for(let x=0;x<16;x++){const p=px(Math.floor((x+.5)*W/16),Math.floor((y+.5)*H/9)),q=col(x,y);if(Math.max(...p.map((v,i)=>Math.abs(v-q[i])))>10)bad.push(x+','+y+'='+p+'/'+q)}
 for(const[x,y,cx,cy]of[[1,1,0,0],[W-2,1,15,0],[1,H-2,0,8],[W-2,H-2,15,8]]){const p=px(x,y),q=col(cx,cy);if(Math.max(...p.map((v,i)=>Math.abs(v-q[i])))>24)bad.push('esquina '+x+','+y+'='+p+'/'+q)}
 last.close();return(bad.length?'MAL '+bad.length+' '+bad.slice(0,4).join(' ')+' · ':'bien · ')+r.join(' ')}
</script>`;
const srv=createServer((q,r)=>{const f=`${D}${q.url}.bin`;if(q.url==='/'){r.setHeader('content-type','text/html');r.end(page)}else if(existsSync(f))r.end(readFileSync(f));else{r.statusCode=404;r.end()}}).listen(0,'127.0.0.1');await new Promise(r=>srv.on('listening',r));
const edge=['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe','C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find(existsSync);
const p=spawn(edge,['--headless=new','--remote-debugging-port=9351',`--user-data-dir=${resolve(D,'edge')}`,'--no-first-run',`http://127.0.0.1:${srv.address().port}/`],{stdio:'ignore'});
let ws;for(let k=0;k<100&&!ws;k++){await new Promise(r=>setTimeout(r,100));try{const t=(await(await fetch('http://127.0.0.1:9351/json/list')).json()).find(t=>t.type==='page'&&t.url.startsWith('http'));if(t)ws=new WebSocket(t.webSocketDebuggerUrl)}catch{}}
await new Promise(r=>ws.onopen=r);let n=0;const ev=e=>new Promise(a=>{const id=++n,h=m=>{const d=JSON.parse(m.data);if(d.id===id){ws.removeEventListener('message',h);a(d.result.result?.value??JSON.stringify(d.result))}};ws.addEventListener('message',h);ws.send(JSON.stringify({id,method:'Runtime.evaluate',params:{expression:e,awaitPromise:true,returnByValue:true}}))});
for(let k=0;k<100&&await ev('typeof test')!=='function';k++)await new Promise(r=>setTimeout(r,100));
let fail=0;for(const t of items){const name=`${t.adapter} · ${t.encoder} · ${t.fw}x${t.fh}→${t.w}x${t.h}`;if(t.err){console.log('NO ABRE',name,t.err);continue}
 for(const hw of['no-preference','prefer-software']){const r=await ev(`test(${t.i},${t.w},${t.h},'${hw}')`);if(!r.startsWith('bien')){fail++;console.log(hw,name,r)}}}
console.log(`${items.length} combinaciones, ${fail} con fallos`);p.kill();srv.close();process.exit(fail?1:0);
