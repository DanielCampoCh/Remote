// Prueba de la consola entre procesos reales, con tuberías nativas de Windows.
import {spawn} from 'node:child_process'; import {rmSync} from 'node:fs';
const D='target/lab',L=process.argv[2]??'target/release/dch-lab.exe'; rmSync(D,{recursive:true,force:true});
const run=(...a)=>{const p=spawn(L,a),o={out:'',p,say:s=>p.stdin.write(s+'\n')};for(const s of[p.stdout,p.stderr])s.setEncoding('utf8').on('data',d=>o.out+=d);o.done=new Promise(r=>p.on('exit',c=>r(c)));return o};
const until=async(o,re,ms=12000)=>{const t=Date.now();for(;;){const m=o.out.match(re);if(m)return m;if(Date.now()-t>ms)throw Error('NO APARECE '+re+'\n'+o.out);await new Promise(r=>setTimeout(r,50))}};
const h=run('host','--data',D+'/h');let rc=1;
try{
 await until(h,/Escriba/,25000);const id=h.out.match(/ID de este equipo: (.*)/)[1].trim(),pw=h.out.match(/temporal: (\w+)/)[1],ips=h.out.match(/Direcciones: (.*)/)[1].trim().split(', ');
 const c=run('connect',id,'--data',D+'/c');await until(c,/Contraseña:/);c.say(pw);await until(h,/Responda/);h.say('s');await until(c,/respuesta en[\s\S]*respuesta en/);h.say('fin');await until(c,/terminada/);await c.done;console.log('=== por ID\n'+c.out);
 for(const ip of ips){const x=run('connect',ip,'--data',D+'/c');await until(x,/Contraseña:/);x.say(pw);const code=await x.done;console.log(`=== por IP ${ip} con la contraseña anterior (salida ${code})\n`+x.out)}
 rc=0
}catch(e){console.log('FALLO',e.message)}
h.say('salir');await Promise.race([h.done,new Promise(r=>setTimeout(r,5000))]);h.p.kill();console.log('=== host\n'+h.out);process.exit(rc);
