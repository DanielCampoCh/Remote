import { duration, invoke, listen, type Inbound } from './api';

const $ = (id: string) => document.getElementById(id)!;
const pause = $('pause') as HTMLButtonElement;
let now: Inbound | null = null;

function draw() {
  if (!now) return;
  $('title').textContent = now.paused ? 'En pausa: solo ven la pantalla' : now.control ? 'Están viendo y controlando este equipo' : 'Están viendo este equipo';
  $('who').textContent = [`ID ${now.id}`, now.name, duration(Date.now() / 1000 - now.started), now.file].filter(Boolean).join(' · ');
  pause.textContent = now.paused ? 'Reanudar' : 'Pausar';
  pause.hidden = !now.pausable;
  document.body.classList.toggle('paused', now.paused);
}
const load = async () => { now = await invoke<Inbound | null>('indicator_info'); draw(); };

pause.onclick = () => void invoke('indicator_pause');
$('end').onclick = () => void invoke('indicator_end');
addEventListener('mousedown', (e) => {
  if (!(e.target as Element).closest('button')) void invoke('indicator_drag');
});
addEventListener('contextmenu', (e) => e.preventDefault());
setInterval(draw, 1000);
// La aplicación pregunta cada segundo; si esta página se bloquea, la sesión se cierra.
Object.assign(window, { dchPing: () => void invoke('indicator_alive') });
await listen('cambio', () => void load());
await load();
await invoke('indicator_ready');
