// La aplicación con el servicio (de prueba, sin privilegios) frente a una copia portátil. Abre la barra roja unos segundos.
// No comprueba el cambio de usuario ni las pantallas de administrador: exigen el servicio instalado.
// Uso: node tests/servicio.mjs [ruta de dch-app.exe]
import {existsSync,readFileSync,writeFileSync,mkdirSync} from 'node:fs';
import {D,L,sleep,check,until,run,page,gone,app,win,nav,finish} from './comun.mjs';
let rc=1;
try{
 const pipe='dch-prueba-'+process.pid,args=['prueba',D+'/servicio',pipe],exe=L.replace('dch-app','dch-service');
 let sv=run('servicio',exe,args);const a=app('a',9341,['--servicio',pipe]),b=app('b',9342);
 const [A,B]=await Promise.all([page(9341,'index.html',25000),page(9342,'index.html',25000)]);
 const val=(p,q)=>until('hay '+q,async()=>{const t=(await p.eval(`document.querySelector('${q}')?.textContent`))??'';return t&&!t.includes('·')&&t},25000);
 const ida=await val(A,'#my-id');let pw=await val(A,'#my-password');await val(B,'#my-id');check(true,'la aplicación muestra el ID y la contraseña del servicio');
 const fresh=async()=>pw=await until('contraseña nueva',async()=>{const n=await val(A,'#my-password');return n!==pw&&n});
 await A.click('.secret:not(.id) button');await fresh();check(true,'cambia la contraseña del servicio');
 await A.fill('#target',ida);await A.fill('#password',pw);await A.click('button.primary');check((await until('error',()=>A.text('p.error'))).includes('mismo equipo'),'no se conecta a su propio servicio');
 await nav(A,3);await until('aviso de servicio',()=>A.text('#service'));await A.click('#offer-files');check(await A.eval(`document.querySelector('#offer-files').checked`),'casilla marcada');await A.shot('ajustes-servicio');await A.click('button.primary');await until('guardado',async()=>(await A.text('.save [role=status]'))==='Guardado');
 await nav(A,1);await nav(A,3);await until('ajustes',()=>A.eval(`document.querySelector('#offer-files')?.checked`));check(true,'los ajustes de recepción llegan al servicio');await nav(A,1);
 const dial=async()=>{await B.fill('#target',ida);await B.fill('#password',pw);await B.click('button.primary')};
 await dial();let q=await page(9341,'consent.html');await until('datos',()=>q.text('#peer'));check(await q.eval(`document.querySelector('#files').checked&&!document.querySelector('#admin').checked`),'el permiso de administrador se ofrece sin marcar');await sleep(1100);await q.shot('consentimiento-servicio');
 await q.click('#deny');check((await until('rechazo',()=>B.text('p.error'))).includes('rechazó'),'rechazar');await gone(9341,'consent.html');
 await fresh();await dial();q=await page(9341,'consent.html');await until('datos',()=>q.text('#peer'));await q.click('#admin');await q.click('#allow');
 const V=await page(9342,'viewer.html');await until('imagen',()=>V.eval(`document.querySelector('#message').hidden&&document.querySelector('#screen').width>100`));
 await until('botón de cambio de usuario',()=>V.eval(`!document.querySelector('#switch').hidden`));check(true,'imagen y botón «Cambiar de usuario»');
 await until('sesión en la ventana',async()=>(await A.text('.live')).includes('Están viendo'));
 const bar=()=>win(`[void][W]::EnumWindows({param($h,$l)if((Class-Of $h) -eq 'DCHRemoteBarra' -and [W]::IsWindowVisible($h)){[Console]::Write("BARRA "+(Text-Of $h))};$true},0)`);
 check((await bar()).includes('controlando'),'la barra roja del servicio está a la vista');
 mkdirSync(D+'/a/Descargas',{recursive:true});writeFileSync(D+'/a/Descargas/nota.txt','hola');await V.click('#files');await until('lista',async()=>(await V.text('#list')).includes('nota.txt'));await V.click(`#list button[aria-label="Traer nota.txt a este equipo"]`);
 await until('copia',async()=>existsSync(D+'/b/Descargas/nota.txt')&&readFileSync(D+'/b/Descargas/nota.txt','utf8')==='hola');check(true,'los archivos pasan por la aplicación del usuario');
 // Al cerrar la aplicación la sesión sigue: la barra permite cortarla.
 await nav(A,2);await until('historial del servicio',async()=>(await A.text('tbody')).includes('Abierta'));check((await A.text('tbody')).includes('Rechazada'),'historial del servicio');await nav(A,1);
 await A.click('.live button');await until('fin',async()=>(await V.text('#message')).includes('finalizó'));check(!(await bar()).includes('BARRA'),'finalizar desde la aplicación cierra la barra');
 // El servicio se cae y vuelve.
 sv.p.kill();await until('aviso',async()=>(await A.text('.notice')).includes('no responde'));check(true,'sin servicio, la aplicación lo explica');
 await sleep(500);sv=run('servicio 2',exe,args);await until('mismo ID',async()=>(await A.eval(`document.querySelector('#my-id').textContent`))===ida&&!(await A.text('.notice')),20000);check(true,'al volver el servicio se reconecta con el mismo ID');rc=0;
}catch(e){console.log('FALLO',e.message)}
finish(rc);
