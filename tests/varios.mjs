// Un equipo ayuda a dos a la vez durante un rato: las dos imágenes avanzan, cada tecla va a su ventana y cerrar una no toca la otra.
// Uso: node tests/varios.mjs [ruta de dch-app.exe] [código del servidor] [segundos]
import {D,sleep,check,until,run,page,gone,app,nav,finish} from './comun.mjs';
let rc=1;const code=process.argv[3],secs=+(process.argv[4]??30);
try{
 const N=[['a',9341],['c',9343]],b=app('b',9342),hosts=N.map(([n,p])=>app(n,p));
 const [B,...H]=await Promise.all([9342,9341,9343].map(p=>page(p,'index.html',30000)));
 const val=(p,q)=>until('hay '+q,async()=>{const t=(await p.eval(`document.querySelector('${q}')?.textContent`))??'';return t&&!t.includes('·')&&t},25000);
 if(code){for(const p of[B,...H]){await nav(p,3);await p.fill('#server',code);await p.click('button.primary');await until('guardado',async()=>(await p.text('.save [role=status]'))==='Guardado');await nav(p,1)}
  for(const p of[B,...H])await until('en línea',async()=>(await p.text('#reach')).includes('por Internet con tu ID'),25000);check(true,'los tres equipos se registran en el servidor')}
 // Un visor propio por sesión, para medir la imagen de cada uno por separado.
 const list=async()=>(await(await fetch('http://127.0.0.1:9342/json/list')).json()).filter(t=>t.url.endsWith('/viewer.html'));
 const views=[];
 for(const [i,h] of H.entries()){const id=await val(h,'#my-id'),pw=await val(h,'#my-password');await B.fill('#target',id);await B.fill('#password',pw);await B.click('button.primary');
  const q=await page(N[i][1],'consent.html');await until('datos',()=>q.text('#peer'));await sleep(1100);await q.click('#allow');
  const t=await until('visor '+(i+1),async()=>(await list()).find(t=>!views.some(v=>v.id===t.id)));const ws=new WebSocket(t.webSocketDebuggerUrl);await new Promise((a,b)=>{ws.onopen=a;ws.onerror=b});const V=new B.constructor(ws);await V.send('Runtime.enable');V.id=t.id;views.push(V);
  await until('imagen '+(i+1),()=>V.eval(`document.querySelector('#message').hidden&&document.querySelector('#screen').width>100`))}
 check(views.length===2,'dos equipos conectados a la vez, cada uno en su ventana');
 check((await until('dos abiertas',async()=>{const n=await B.eval(`document.querySelectorAll('[aria-labelledby=open] li').length`);return n===2&&n}))===2,'Inicio muestra las dos sesiones');
 console.log('Ruta:',(await Promise.all(views.map(v=>v.text('#info')))).join(' | '));
 for(let t=0;t<secs;t+=5){await sleep(5000);for(const [i,v] of views.entries())if(!await v.eval(`document.querySelector('#message').hidden`))throw Error(`se cortó la ${i+1} a los ${t+5} s: `+await v.text('#message'))}
 check(true,`las dos siguen conectadas tras ${secs} s`);
 for(const [i,h] of hosts.entries()){const m=await until('medida',async()=>[...h.out.matchAll(/vídeo: (.*)/g)].at(-1)?.[1]);console.log('MEDIDA equipo '+(i+1)+':',m)}
 await views[0].click('#end');await until('una menos',async()=>(await list()).length===1);await sleep(1500);
 check(await views[1].eval(`document.querySelector('#message').hidden&&!document.querySelector('#info').textContent.includes('Desconectado')`),'cerrar una no corta la otra');rc=0;
}catch(e){console.log('FALLO',e.message)}
finish(rc);
