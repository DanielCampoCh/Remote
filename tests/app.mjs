// Recorrido completo de la aplicación en este equipo: dos copias reales, manejadas por sus propias páginas.
// Mueve el mouse unos segundos: mejor no usar el equipo mientras tanto. Solo pulsa sobre una ventana propia (tests/objetivo.ps1).
// Uso: node tests/app.mjs [ruta de dch-app.exe]    Capturas de las ventanas (nunca del visor): target/capturas
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {D,L,sleep,check,until,run,ps,page,gone,app,win,nav,finish} from './comun.mjs';
let rc=1;
try{
 const a=app('a',9341),b=app('b',9342);const [A,B]=await Promise.all([page(9341,'index.html',25000),page(9342,'index.html',25000)]);
 const val=(p,q)=>until('hay '+q,async()=>{const t=(await p.eval(`document.querySelector('${q}')?.textContent`))??'';return t&&!t.includes('·')&&t},25000);
 const ida=await val(A,'#my-id'),idb=await val(B,'#my-id');let pw=await val(A,'#my-password');check(/^\d{9}$/.test(ida)&&ida!==idb&&pw.length===8,'dos equipos con ID y contraseña');
 await until('A aparece en la red de B',async()=>(await B.text('.list')).replace(/\s/g,'').includes(ida));
 // Ajustes
 await nav(B,3);await B.fill('#name','Equipo de Ana');await B.fill('#server','mal');await B.click('button.primary');check((await until('error de código',()=>B.text('.notice'))).includes('código del servidor'),'un código de servidor incorrecto se rechaza');
 const srv=run('servidor',L.replace('dch-app','dch-server'),['--datos',D+'/servidor','--http','127.0.0.1:0','--udp','0']);const code=(await until('servidor en marcha',async()=>srv.out.match(/http:\S+#\S+/)))[0];await B.fill('#server',code);await B.click('#background');await B.shot('ajustes');await B.click('button.primary');await until('guardado',async()=>(await B.text('.save [role=status]'))==='Guardado');
 await nav(B,1);await nav(B,3);await until('ajustes releídos',async()=>(await B.eval(`document.querySelector('#name')?.value`))==='Equipo de Ana');check(true,'los ajustes se guardan');await nav(B,1);
 await nav(A,3);await A.fill('#server',code);await A.click('button.primary');await until('guardado',async()=>(await A.text('.save [role=status]'))==='Guardado');await nav(A,1);for(const p of[A,B])await until('en línea',async()=>(await p.text('#reach')).includes('por Internet con tu ID'));check(true,'los dos equipos se registran en el servidor propio');
 const dial=async(p,wait=true)=>{await B.fill('#target',ida);await B.fill('#password',p);await B.click('button.primary');if(!wait)return;return until('hay respuesta',()=>B.text('p.error'))};
 check((await dial('22222222')).includes('Contraseña incorrecta'),'contraseña incorrecta: se explica');
 check((await until('no se conecta a sí mismo',async()=>{await B.fill('#target',idb);await B.click('button.primary');await sleep(200);return B.text('p.error')})).includes('mismo equipo'),'no permite conectarse a sí mismo');
 await A.theme('light');await A.shot('inicio-claro');await A.theme('dark');await A.shot('inicio-oscuro');await A.theme('light');
 // Rechazo
 await dial(pw,false);let q=await page(9341,'consent.html');await until('datos',()=>q.text('#peer'));
 check((await q.text('#peer')).replace(/\s/g,'')===idb&&(await q.text('dl')).includes('Equipo de Ana'),'la pregunta muestra el ID real y el nombre');
 check(await q.eval(`document.querySelector('#allow').disabled`),'no se puede aceptar durante el primer segundo');await sleep(1100);await q.theme('light');await q.shot('consentimiento');await q.theme('dark');await q.shot('consentimiento-oscuro');
 await q.click('#deny');check((await until('rechazo',()=>B.text('p.error'))).includes('rechazó'),'rechazo: llega al otro equipo');await gone(9341,'consent.html');
 // Cancelar mientras espera
 pw=await until('contraseña nueva',async()=>{const n=await val(A,'#my-password');return n!==pw&&n});check(true,'la contraseña cambia tras usarse');
 await dial(pw,false);await page(9341,'consent.html');await B.click('form button');await gone(9341,'consent.html');check(true,'cancelar cierra la pregunta en el otro equipo');
 // Sesión
 pw=await until('contraseña nueva',async()=>{const n=await val(A,'#my-password');return n!==pw&&n});
 const w=run('ventana','powershell',ps(readFileSync('tests/objetivo.ps1','utf8')));
 await dial(pw,false);q=await page(9341,'consent.html');await until('datos',()=>q.text('#peer'));check(await q.eval(`[!document.querySelector('#files').checked,document.querySelector('#control').checked,document.querySelector('#clipboard').checked].every(Boolean)`),'permisos propuestos según los ajustes');await q.click('#files');await q.click('#allow');
 const V=await page(9342,'viewer.html'),I=await page(9341,'indicator.html');await until('indicador',()=>I.text('#who'));
 check((await I.text('#title')).includes('controlando')&&(await I.text('#who')).includes('Equipo de Ana'),'indicador: dice quién y qué');await I.shot('indicador');
 const m=await until('ventana de prueba',async()=>w.out.match(/LISTA (\d+) (\d+) (\d+) (\d+)|TAPADA.*/));if(!m[1])throw Error(m[0]);const [,x,y,W,H]=m.map(Number),fx=x/(W-1),fy=y/(H-1);
 await V.click('#full');let size;await until('pantalla completa',async()=>{size=await V.eval(`[document.body.classList.contains('full'),innerWidth*devicePixelRatio,innerHeight*devicePixelRatio,screen.width,screen.height].join()`);return size.startsWith(`true,${W},${H}`)},4000).catch(async e=>{throw Error(e.message+': '+size+(await V.eval('screenX')<=-32000?' (alguien minimizó el visor durante la prueba)':''))});check(true,'pantalla completa');await V.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:600,y:1});await sleep(100);await V.click('#full');await until('vuelve a su tamaño',()=>V.eval(`!document.body.classList.contains('full')&&innerWidth*devicePixelRatio<${W}`));
 const rgb=await until('el visor muestra la ventana',async()=>{const p=await V.eval(`(()=>{const c=document.querySelector('#screen');return document.querySelector('#message').hidden&&[...c.getContext('2d').getImageData(${fx-.02}*c.width,${fy}*c.height,1,1).data].slice(0,3)})()`);return p&&Math.max(...p.map((v,i)=>Math.abs(v-[96,224,224][i])))<=6&&p});check(true,'imagen correcta en el visor: '+rgb);
 const hit=async()=>{const r=await V.eval(`(()=>{const r=document.querySelector('#screen').getBoundingClientRect();return[r.x+${fx}*r.width,r.y+${fy}*r.height]})()`);await V.mouse(...r)};
 await hit();const k=await until('clic',async()=>w.out.match(/CLIC Left (\d+),(\d+)[\s\S]*SUELTA/));
 // Medio píxel del visor puede ser más de uno en la pantalla remota, que es mayor.
 check(Math.abs(k[1]-192)<=3&&Math.abs(k[2]-130)<=3,`clic en su sitio: ${k[1]},${k[2]} (se pidió 192,130)`);
 for(const type of['rawKeyDown','keyUp'])await V.send('Input.dispatchKeyEvent',{type,code:'F13',key:'F13',windowsVirtualKeyCode:124});await until('tecla',async()=>w.out.includes('TECLA F13'));check(true,'tecla');
 const fps=await until('medidas',async()=>[...a.out.matchAll(/vídeo: (.*)/g)].slice(1).at(-1)?.[1]);console.log('MEDIDA',fps);
 // Tamaño real y vuelta
 await V.click('#size');check(await V.eval(`(()=>{const c=document.querySelector('#screen');return c.width===${W}&&Math.round(c.getBoundingClientRect().width*devicePixelRatio)===${W}})()`),'tamaño real: un píxel por píxel');await V.click('#size');
 console.log('Monitores:',await V.eval(`[...document.querySelector('#monitor').options].map(o=>o.text).join(', ')`));
 // Archivos
 const inbox=`${D}/a/Descargas`,body='dch'.repeat(700000);mkdirSync(inbox+'/Álbum/dos',{recursive:true});writeFileSync(inbox+'/Álbum/dos/foto.txt',body);writeFileSync(inbox+'/nota.txt','hola');
 await V.click('#files');await until('lista remota',async()=>(await V.text('#list')).includes('nota.txt'));
 for(const n of['Álbum','nota.txt'])await V.click(`#list button[aria-label="Traer ${n} a este equipo"]`);
 await until('dos copias',async()=>(await V.eval(`document.querySelector('#jobs').innerText.match(/Listo/g)?.length`))===2);
 check(readFileSync(`${D}/b/Descargas/Álbum/dos/foto.txt`,'utf8')===body&&readFileSync(`${D}/b/Descargas/nota.txt`,'utf8')==='hola','trae una carpeta y un archivo');
 writeFileSync(D+'/subida ñ.txt',body);const abs=process.cwd()+'\\'+D.replaceAll('/','\\')+'\\subida ñ.txt';await V.click('#send');
 await until('selector de archivos',async()=>(await win(`$d=0;[void][W]::EnumWindows({param($h,$l)if((Pid-Of $h) -eq ${b.p.pid} -and (Class-Of $h) -eq '#32770' -and [W]::IsWindowVisible($h)){$script:d=$h};$true},0);if($d){$script:e=0;[void][W]::EnumChildWindows($d,{param($h,$l)if((Class-Of $h) -eq 'Edit' -and [W]::GetDlgCtrlID($h) -eq 1148){$script:e=$h};$true},0);if($e){[void][W]::SendMessage($e,12,0,'${abs}');[void][W]::PostMessage($d,273,1,0);[Console]::Write('ELEGIDO')}}`)).includes('ELEGIDO'));
 await until('envío',async()=>existsSync(inbox+'/subida ñ.txt')&&readFileSync(inbox+'/subida ñ.txt','utf8')===body);check(true,'envía un archivo elegido en el selector de Windows');await until('aparece en la lista',async()=>(await V.text('#list')).includes('subida ñ.txt'));await V.eval(`document.querySelector('#stage').style.visibility='hidden'`);await V.shot('archivos');await V.eval(`document.querySelector('#stage').style.visibility=''`);
 check((await I.text('#who')).includes('Recibido: subida'),'el indicador nombra el archivo');await V.click('#files');
 await I.click('#pause');await until('pausa',async()=>(await V.text('#info')).includes('pausó'));const n=w.out.length;await hit();await sleep(700);check(w.out.length===n&&await V.eval(`document.querySelector('#files').hidden`),'pausa desde el indicador: ni control ni archivos');await I.shot('indicador-pausa');
 await I.click('#pause');await until('reanudado',async()=>(await V.text('#info')).includes('Ver y controlar'));
 // Los dos equipos son el mismo: sin cortar aquí las teclas que vuelven, se reenviarían sin fin.
 // Teclado completo, con el foco en un botón y el panel de archivos abierto: el peor caso.
 // La tecla lleva código de F24 y posición de F15. Si pasa por el otro equipo vuelve como F15 (126); si se queda aquí, como F24 (135).
 await V.eval(`window.seen=[];addEventListener('keydown',e=>{if(e.code!=='Escape')e.stopImmediatePropagation();seen.push((e.ctrlKey?'Ctrl+':'')+e.keyCode)},true);addEventListener('keyup',e=>e.stopImmediatePropagation(),true);document.querySelector('#files').click();document.querySelector('#send').focus()`);
 const type=keys=>win(`$v=0;[void][W]::EnumWindows({param($h,$l)if((Pid-Of $h) -eq ${b.p.pid} -and (Text-Of $h) -like '*- DCH Remote'){$script:v=$h};$true},0);if([W]::GetForegroundWindow() -ne $v){[W]::keybd_event(0x12,0x38,0,0);[void][W]::SetForegroundWindow($v);[W]::keybd_event(0x12,0x38,2,0)};Start-Sleep -Milliseconds 600;if([W]::GetForegroundWindow() -eq $v){[Console]::Write('DELANTE');${keys}}`);
 const K=(vk,scan,f)=>`[W]::keybd_event(${vk},${scan},${f},0);Start-Sleep -Milliseconds 30;`,F=K(0x87,0x66,0)+K(0x87,0x66,2);
 const got=async()=>{await sleep(400);return V.eval(`(()=>{const r=seen.filter(k=>/12[6]|135/.test(k)).join();seen=[];return r})()`)};
 if((await type(K(0x11,0x1d,0)+F+K(0x11,0x1d,2))).includes('DELANTE')){let r=await got();check(r==='Ctrl+126','con el foco en un botón, el atajo va al otro equipo: '+r);
  await type(K(0x11,0x1d,0)+K(0x12,0x38,0)+K(0x24,0x47,1)+K(0x24,0x47,3)+K(0x12,0x38,2)+K(0x11,0x1d,2)+'Start-Sleep -Milliseconds 300;'+F);r=await got();check(r.endsWith('135')&&await V.eval(`!document.querySelector('#local').hidden`),'Ctrl+Alt+Inicio trae el teclado a este equipo: '+r);
  await type(K(0x1b,0x01,0)+K(0x1b,0x01,2)+'Start-Sleep -Milliseconds 300;'+F);r=await got();check(r==='126','Esc lo devuelve al otro equipo: '+r)}
 else console.log('OMITIDA: el visor no estaba en primer plano para probar el teclado completo');
 await V.eval(`document.querySelector('#files').click()`);
 let t=Date.now();await I.click('#end');await until('fin en el visor',async()=>(await V.text('#message')).includes('finalizó'));check(Date.now()-t<1000,`finalizar desde el indicador: ${Date.now()-t} ms`);await V.click('#end');await gone(9342,'viewer.html');
 // Solo ver, y aviso al cerrar con una sesión abierta
 pw=await until('contraseña nueva',async()=>{const n=await val(A,'#my-password');return n!==pw&&n});await dial(pw,false);q=await page(9341,'consent.html');await until('datos',()=>q.text('#peer'));await q.click('#control');await q.click('#allow');
 const V2=await page(9342,'viewer.html');await until('solo ver',async()=>(await V2.text('#info')).includes('Solo ver'));const n2=w.out.length;
 await V2.eval(`(()=>{const c=document.querySelector('#screen'),r=c.getBoundingClientRect();for(const t of['mousedown','mouseup'])c.dispatchEvent(new MouseEvent(t,{clientX:r.x+${fx}*r.width,clientY:r.y+${fy}*r.height}))})()`);await sleep(500);check(w.out.length===n2,'solo ver: no controla');await A.shot('inicio-en-sesion');
 const close=pid=>win(`[void][W]::EnumWindows({param($h,$l)if((Pid-Of $h) -eq ${pid} -and (Text-Of $h) -ceq 'DCH Remote' -and (Class-Of $h) -notlike 'tray*'){[void][W]::PostMessage($h,16,0,0)};$true},0)`);
 const visible=async pid=>(await win(`[void][W]::EnumWindows({param($h,$l)if((Pid-Of $h) -eq ${pid} -and (Text-Of $h) -ceq 'DCH Remote' -and [W]::IsWindowVisible($h)){[Console]::Write('VISIBLE')};$true},0)`)).includes('VISIBLE');
 // Segundo plano
 await close(a.p.pid);await until('se oculta',async()=>!(await visible(a.p.pid)));check(a.p.exitCode===null&&await V2.eval(`document.querySelector('#message').hidden`),'cerrar la ventana deja el programa y la sesión en marcha');
 await nav(A,3);await A.click('#background');await A.click('button.primary');await until('guardado',async()=>(await A.text('.save [role=status]'))==='Guardado');await nav(A,1);
 await close(a.p.pid);await until('aviso al cerrar',()=>A.text('dialog'));await A.shot('aviso-cerrar');await A.click('dialog button');check(await V2.eval(`document.querySelector('#message').hidden`),'cerrar con sesión abierta: pregunta y permite seguir');
 // Indicador bloqueado
 t=Date.now();I.eval('for(;;){}').catch(()=>{});await until('cierre por indicador bloqueado',async()=>(await V2.text('#message')).includes('finalizó'),14000);check(true,`si el indicador se bloquea, la sesión se cierra (${((Date.now()-t)/1000).toFixed(1)} s)`);
 await V2.eval('1');await sleep(2500);const I2=await page(9341,'indicator.html',12000);await until('indicador nuevo',()=>I2.eval('typeof dchPing==="function"'));
 pw=await until('contraseña nueva',async()=>{const n=await val(A,'#my-password');return n!==pw&&n});await until('acepta otra sesión',async()=>{await dial(pw,false);q=await page(9341,'consent.html',2500);return q},9000);await q.click('#allow');
 await until('indicador nuevo con sesión',()=>I2.text('#who'));check(true,'tras el bloqueo hay un indicador nuevo que funciona');await I2.click('#end');await until('fin',async()=>!(await A.text('.live')));
 // Historial
 await nav(A,2);await until('historial',()=>A.text('tbody'));await sleep(200);const h=await A.text('tbody');console.log(h.replace(/\s*\n\s*/g,' | ').slice(0,900));check(['Contraseña incorrecta','Rechazada','Cancelada','Finalizada aquí','ver pantalla','archivos'].every(s=>h.toLowerCase().includes(s.toLowerCase())),'historial del equipo asistido');await A.theme('light');await A.shot('historial');await A.theme('dark');await A.shot('historial-oscuro');
 await nav(B,2);check((await until('historial B',()=>B.text('tbody'))).includes('Finalizada por el otro equipo'),'historial del controlador');
 const codes=[];for(const o of[b,a]){await close(o.p.pid);codes.push(await Promise.race([o.done,sleep(6000).then(()=>'no salió')]))}check(codes.every(c=>c===0),'las dos aplicaciones salen limpias: '+codes);rc=0;
}catch(e){console.log('FALLO',e.message)}
finish(rc);
