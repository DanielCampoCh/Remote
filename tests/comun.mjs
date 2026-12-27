// Utilidades de las pruebas que manejan la aplicación por sus propias páginas.
import {spawn} from 'node:child_process';import {mkdirSync,rmSync,writeFileSync} from 'node:fs';
export const D='target/prueba-app',C='target/capturas',L=process.argv[2]??'target/release/dch-app.exe';
rmSync(D,{recursive:true,force:true,maxRetries:30,retryDelay:200});mkdirSync(C,{recursive:true});
export const sleep=ms=>new Promise(r=>setTimeout(r,ms)),all=[];
export const check=(c,m)=>{if(!c)throw Error(m);console.log('OK',m)};
export const until=async(what,f,ms=15000)=>{const t=Date.now();for(;;){const v=await f().catch(()=>0);if(v)return v;if(Date.now()-t>ms)throw Error('NO OCURRE: '+what);await sleep(60)}};
export const run=(name,cmd,a,env={})=>{const p=spawn(cmd,a,{env:{...process.env,...env}}),o={name,out:'',p};for(const s of[p.stdout,p.stderr])s.setEncoding('utf8').on('data',d=>o.out+=d);p.on('error',e=>o.out+=e);o.done=new Promise(r=>p.on('exit',c=>r(c)));all.push(o);return o};
export const ps=s=>['-NoProfile','-STA','-EncodedCommand',Buffer.from(s,'utf16le').toString('base64')];
export class Page{
 constructor(ws){this.ws=ws;this.n=0;this.wait=new Map();ws.onmessage=e=>{const m=JSON.parse(e.data);if(m.method==='Runtime.exceptionThrown')console.log('EXCEPCIÓN EN PÁGINA',m.params.exceptionDetails.exception?.description);const w=this.wait.get(m.id);if(w){this.wait.delete(m.id);m.error?w[1](Error(m.error.message)):w[0](m.result)}}}
 send(method,params={}){return new Promise((a,b)=>{const id=++this.n;this.wait.set(id,[a,b]);this.ws.send(JSON.stringify({id,method,params}))})}
 async eval(e){const r=await this.send('Runtime.evaluate',{expression:e,awaitPromise:true,returnByValue:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??'error en la página');return r.result.value}
 text(q){return this.eval(`document.querySelector(${JSON.stringify(q)})?.innerText.trim()??''`)}
 async mouse(x,y){for(const type of['mouseMoved','mousePressed','mouseReleased'])await this.send('Input.dispatchMouseEvent',{type,x,y,button:type==='mouseMoved'?'none':'left',clickCount:1})}
 // Pulsa cuando la posición deja de cambiar: el desplazamiento de la página tarda un instante en aplicarse.
 async click(q){let last='';const p=await until('se puede pulsar '+q,async()=>{const r=await this.eval(`(()=>{const e=document.querySelector(${JSON.stringify(q)});if(!e||e.disabled)return;e.scrollIntoView({block:'nearest'});const r=e.getBoundingClientRect();return[r.x+r.width/2,r.y+r.height/2]})()`),same=r&&r.join()===last;last=r?.join();return same&&r});await this.mouse(...p)}
 async fill(q,t){await until("existe "+q,()=>this.eval(`!!document.querySelector("${q}:not(:disabled)")`));await this.eval(`document.querySelector(${JSON.stringify(q)}).focus();document.querySelector(${JSON.stringify(q)}).select()`);await this.send('Input.insertText',{text:t})}
 async shot(n){const r=await this.send('Page.captureScreenshot',{format:'png'});writeFileSync(`${C}/${n}.png`,Buffer.from(r.data,'base64'))}
 async theme(t){await this.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:t}]});await sleep(80)}
}
export const page=(port,file,ms)=>until(`se abre ${file}`,async()=>{const l=await(await fetch(`http://127.0.0.1:${port}/json/list`)).json(),t=l.find(t=>t.url.endsWith('/'+file)||(file==='index.html'&&new URL(t.url).pathname==='/'));if(!t)return;
 const ws=new WebSocket(t.webSocketDebuggerUrl);await new Promise((a,b)=>{ws.onopen=a;ws.onerror=b});const p=new Page(ws);await p.send('Runtime.enable');return p},ms);
export const gone=(port,file)=>until(`se cierra ${file}`,async()=>!(await(await fetch(`http://127.0.0.1:${port}/json/list`)).json()).some(t=>t.url.endsWith('/'+file)));
export const app=(n,port,more=[])=>run(n,L,['--data',`${D}/${n}`,...more],{WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:`--remote-debugging-port=${port}`,RUST_LOG:'dch_host=info,dch_app=info'});
export const W32=`Add-Type 'using System;using System.Text;using System.Runtime.InteropServices;public class W{public delegate bool F(IntPtr h,IntPtr l);[DllImport("user32.dll")]public static extern bool EnumWindows(F f,IntPtr l);[DllImport("user32.dll")]public static extern bool EnumChildWindows(IntPtr p,F f,IntPtr l);[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetWindowTextW(IntPtr h,StringBuilder s,int n);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetClassNameW(IntPtr h,StringBuilder s,int n);[DllImport("user32.dll")]public static extern bool PostMessage(IntPtr h,uint m,IntPtr a,IntPtr b);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern IntPtr SendMessage(IntPtr h,uint m,IntPtr a,string b);[DllImport("user32.dll")]public static extern bool IsWindowVisible(IntPtr h);[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);[DllImport("user32.dll")]public static extern int GetDlgCtrlID(IntPtr h);[DllImport("user32.dll")]public static extern void keybd_event(byte v,byte s,uint f,IntPtr e);}';function Text-Of($h){$s=New-Object Text.StringBuilder 200;[void][W]::GetWindowTextW($h,$s,200);"$s"};function Pid-Of($h){$p=0;[void][W]::GetWindowThreadProcessId($h,[ref]$p);$p};function Class-Of($h){$s=New-Object Text.StringBuilder 200;[void][W]::GetClassNameW($h,$s,200);"$s"};`;
export const win=async s=>{const o=run('windows','powershell',ps(W32+s));await o.done;return o.out};
export const nav=(p,n)=>p.click(`nav button:nth-child(${n})`);
/** Cierra lo que siga abierto y termina, mostrando los registros si algo falló. */
export const finish=rc=>{for(const o of all){if(o.p.exitCode===null)o.p.kill();if(rc&&o.out)console.log('=== '+o.name+'\n'+o.out.slice(-1800))}process.exit(rc)};
