import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { invoke, type Monitor, type ViewerState } from './api';
import { show as showFiles } from './files';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const area = $('area'), screen = $<HTMLCanvasElement>('screen'), ptr = $<HTMLCanvasElement>('pointer');
const message = $('message'), full = $<HTMLButtonElement>('full'), end = $<HTMLButtonElement>('end');
const g = screen.getContext('2d', { alpha: false, desynchronized: true })!;
// Última imagen a su tamaño original: permite repintar al cambiar la ventana.
const native = document.createElement('canvas'), ng = native.getContext('2d', { alpha: false })!;
native.width = 16;
native.height = 9;
let real = false;

let control = false, ended = false, inside = false;
let rect = { left: 0, top: 0, width: 1, height: 1 };
let shape: { hx: number; hy: number; css: string } | undefined;
let remote: { x: number; y: number; visible: boolean } | undefined;

// --- Órdenes: en orden y de una en una ---------------------------------
const queue: string[] = [];
let sending = false;
async function post(order: string) {
  // De varios movimientos pendientes solo importa el último.
  if (order.startsWith('m ') && queue.at(-1)?.startsWith('m ')) queue.pop();
  queue.push(order);
  if (sending) return;
  sending = true;
  while (queue.length) await invoke('viewer_orders', { orders: queue.splice(0) }).catch(console.error);
  sending = false;
}

// --- Tamaño y puntero ---------------------------------------------------
function layout() {
  const d = devicePixelRatio, w = area.clientWidth * d, h = area.clientHeight * d;
  const k = real ? 1 : Math.min(w / native.width, h / native.height) || 1;
  // Todo en píxeles reales de esta pantalla: un lienzo desalineado se vería borroso.
  const cw = Math.max(1, Math.round(native.width * k)), ch = Math.max(1, Math.round(native.height * k));
  const x = Math.max(0, Math.floor((w - cw) / 2)), y = Math.max(0, Math.floor((h - ch) / 2));
  Object.assign(screen.style, { width: `${cw / d}px`, height: `${ch / d}px`, left: `${x / d}px`, top: `${y / d}px` });
  if (screen.width !== cw || screen.height !== ch) {
    screen.width = cw;
    screen.height = ch;
  }
  paint();
  measure();
}
/** Reduce con calidad: sin esto, las líneas finas y las letras pequeñas desaparecen. */
function paint() {
  g.imageSmoothingEnabled = screen.width !== native.width || screen.height !== native.height;
  g.imageSmoothingQuality = 'high';
  g.drawImage(native, 0, 0, screen.width, screen.height);
}
function measure() {
  rect = screen.getBoundingClientRect();
  pointer();
}
new ResizeObserver(layout).observe(area);
// También al pasar a un monitor con otra escala.
addEventListener('resize', layout);
area.addEventListener('scroll', measure);
function pointer() {
  // Con control y el mouse encima, el cursor local ya tiene la forma remota y no lleva retraso.
  ptr.hidden = !(shape && remote?.visible) || (control && inside);
  if (ptr.hidden || !shape || !remote) return;
  ptr.style.left = `${screen.offsetLeft + (remote.x / 65535) * screen.offsetWidth - shape.hx}px`;
  ptr.style.top = `${screen.offsetTop + (remote.y / 65535) * screen.offsetHeight - shape.hy}px`;
}
function cursor(b: Uint8Array) {
  const v = new DataView(b.buffer, b.byteOffset), w = v.getUint16(1, true), h = v.getUint16(3, true);
  const hx = v.getUint16(5, true), hy = v.getUint16(7, true);
  ptr.width = w;
  ptr.height = h;
  ptr.getContext('2d')!.putImageData(new ImageData(new Uint8ClampedArray(b.slice(9)), w, h), 0, 0);
  shape = { hx, hy, css: `url(${ptr.toDataURL()}) ${hx} ${hy}, default` };
  applyCursor();
  pointer();
}
const applyCursor = () => { screen.style.cursor = control && shape ? shape.css : 'default'; };

// --- Vídeo ----------------------------------------------------------------
let decoder: VideoDecoder | undefined, config = '', received = 0, waitKey = true;
function codecOf(d: Uint8Array) {
  for (let i = 0; i < d.length - 7; i++)
    if (d[i] === 0 && d[i + 1] === 0 && d[i + 2] === 1 && (d[i + 3]! & 31) === 7)
      return 'avc1.' + [4, 5, 6].map((k) => d[i + k]!.toString(16).padStart(2, '0')).join('');
  return undefined;
}
function broken(e: unknown) {
  // Se confirma lo recibido para que pueda llegar la imagen completa que se pide.
  console.error(e);
  decoder = undefined;
  config = '';
  waitKey = true;
  void post(`a ${received}`);
  void post('k');
}
function start(codec: string, name: string) {
  const d = new VideoDecoder({
    output(f) {
      if (d !== decoder) return f.close();
      const seq = f.timestamp / 1000, resized = native.width !== f.displayWidth || native.height !== f.displayHeight;
      if (resized) {
        native.width = f.displayWidth;
        native.height = f.displayHeight;
      }
      ng.drawImage(f, 0, 0);
      f.close();
      if (resized) layout();
      else paint();
      if (!ended) message.hidden = true;
      void post(`a ${seq}`);
    },
    error(e) { if (d === decoder) broken(e); },
  });
  d.configure({ codec, optimizeForLatency: true });
  decoder = d;
  config = name;
}
function frame(b: Uint8Array) {
  const v = new DataView(b.buffer, b.byteOffset), key = b[1] === 1, seq = v.getUint32(2, true);
  const data = b.slice(10);
  received = seq;
  if (key) {
    const codec = codecOf(data);
    if (!codec) return broken('imagen completa sin SPS');
    const name = `${codec} ${v.getUint16(6, true)}x${v.getUint16(8, true)}`;
    if (!decoder || config !== name) {
      decoder?.close();
      start(codec, name);
    }
    waitKey = false;
  }
  if (waitKey || !decoder) return void post(`a ${seq}`);
  try {
    decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: seq * 1000, data }));
  } catch (e) {
    broken(e);
  }
}
const issues: Record<number, string> = {
  1: 'El otro equipo muestra una pantalla protegida de Windows\n(permiso de administrador, bloqueo o inicio de sesión).\nDebe atenderla quien está delante.',
  2: 'Este monitor todavía no es compatible.',
  3: 'No se puede capturar la pantalla. Reintentando…',
};
function say(text: string) {
  message.textContent = text;
  message.hidden = false;
}
async function pull() {
  for (;;) {
    const r = await fetch('http://dchmedia.localhost/next');
    if (!r.ok) return;
    const b = new Uint8Array(await r.arrayBuffer()), v = new DataView(b.buffer);
    for (let o = 0; o < b.length; ) {
      const n = v.getUint32(o, true), m = b.subarray(o + 4, o + 4 + n);
      o += 4 + n;
      if (m[0] === 1) frame(m);
      else if (m[0] === 2) cursor(m);
      else if (m[0] === 3 && !ended) say(issues[m[1]!] ?? 'Sin imagen.');
      else if (m[0] === 4) {
        const p = new DataView(m.buffer, m.byteOffset);
        remote = { x: p.getUint16(1, true), y: p.getUint16(3, true), visible: m[5] === 1 };
        pointer();
      }
    }
  }
}

// --- Entrada ----------------------------------------------------------------
const clamp = (v: number, n: number) => Math.max(0, Math.min(65535, Math.round((v / n) * 65535)));
const at = (e: MouseEvent) => `${clamp(e.clientX - rect.left, rect.width - 1)} ${clamp(e.clientY - rect.top, rect.height - 1)}`;
const buttons = [0, 2, 1, 3, 4];
screen.addEventListener('pointermove', (e) => { if (control) void post(`m ${at(e)}`); });
screen.addEventListener('pointerenter', () => { inside = true; pointer(); });
screen.addEventListener('pointerleave', () => { inside = false; pointer(); });
screen.addEventListener('pointerdown', (e) => screen.setPointerCapture(e.pointerId));
// Con varios botones a la vez solo hay "pointerdown" para el primero; los de mouse llegan siempre.
const press = (down: 0 | 1) => (e: MouseEvent) => {
  e.preventDefault();
  const b = buttons[e.button];
  if (control && b !== undefined) void post(`b ${b} ${down} ${at(e)}`);
};
screen.addEventListener('mousedown', (e) => { release(); keep(false); press(1)(e); });
screen.addEventListener('mouseup', press(0));
addEventListener('contextmenu', (e) => e.preventDefault());
let ax = 0, ay = 0;
screen.addEventListener('wheel', (e) => {
  e.preventDefault();
  if (!control) return;
  const k = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1.2;
  ax += e.deltaX * k;
  ay -= e.deltaY * k;
  const x = Math.trunc(ax), y = Math.trunc(ay);
  ax -= x;
  ay -= y;
  if (x || y) void post(`w ${x} ${y} ${at(e)}`);
}, { passive: false });
function key(e: KeyboardEvent, down: 0 | 1) {
  if (local) {
    if (down && e.code === 'Escape') { release(); keep(false); }
    return;
  }
  if (!control) return;
  e.preventDefault();
  if (!e.code) return;
  // Windows solo avisa de que se suelta esta tecla.
  if (!down && e.code === 'PrintScreen') void post('t PrintScreen 1');
  void post(`t ${e.code} ${down}`);
}
addEventListener('keydown', (e) => key(e, 1));
addEventListener('keyup', (e) => key(e, 0));
addEventListener('blur', () => { keep(false); void post('r'); });

// Con esta ventana delante, todo el teclado es del otro equipo, también lo que Windows se reserva y
// aunque se acabe de usar un botón. Solo Ctrl+Alt+Inicio lo trae aquí, hasta volver a la imagen.
const combos = $('combos');
let local = false, grabbed = false;
function grab() {
  if ((control && !local) === grabbed) return;
  grabbed = !grabbed;
  void invoke('viewer_keys', { on: grabbed });
}
function keep(on: boolean) {
  local = on;
  $('local').hidden = !on;
  grab();
}
const release = () => (document.activeElement as HTMLElement | null)?.blur();
const sets: [string, string[]][] = [
  ['Alt + Tab', ['AltLeft', 'Tab']],
  ['Tecla Windows', ['MetaLeft']],
  ['Windows + D (escritorio)', ['MetaLeft', 'KeyD']],
  ['Windows + E (archivos)', ['MetaLeft', 'KeyE']],
  ['Windows + R (ejecutar)', ['MetaLeft', 'KeyR']],
  ['Ctrl + Mayús + Esc (tareas)', ['ControlLeft', 'ShiftLeft', 'Escape']],
  ['Alt + F4 (cerrar)', ['AltLeft', 'F4']],
  ['Impr Pant', ['PrintScreen']],
];
combos.prepend(...sets.map(([name, codes]) => {
  const b = document.createElement('button');
  b.type = 'button';
  b.textContent = name;
  b.onclick = () => {
    combos.hidePopover();
    for (const c of codes) void post(`t ${c} 1`);
    for (const c of codes.toReversed()) void post(`t ${c} 0`);
  };
  return b;
}));

// --- Barra --------------------------------------------------------------------
// Pulsar la barra con el mouse no le quita el teclado al otro equipo.
$('bar').addEventListener('mousedown', (e) => { if ((e.target as Element).closest('button')) e.preventDefault(); });
const size = $<HTMLButtonElement>('size'), monitor = $<HTMLSelectElement>('monitor'), keys = $<HTMLButtonElement>('keys');
size.onclick = () => {
  real = !real;
  area.classList.toggle('real', real);
  size.textContent = real ? 'Ajustar a la ventana' : 'Tamaño real';
  layout();
};
monitor.onchange = () => { void invoke('viewer_screen', { name: monitor.value }); release(); };
function monitors(all: Monitor[]) {
  monitor.replaceChildren(...all.map((m, i) => new Option(`Monitor ${i + 1}: ${m.width}×${m.height}${m.primary ? ' (principal)' : ''}`, m.name, m.current, m.current)));
  monitor.hidden = all.length < 2;
}
full.onclick = async () => {
  release();
  const on = await invoke<boolean>('viewer_fullscreen');
  document.body.classList.toggle('full', on);
  full.textContent = on ? 'Salir de pantalla completa' : 'Pantalla completa';
};
$('switch').onclick = () => { void invoke('viewer_switch_user'); release(); };
end.onclick = () => void invoke('viewer_end');
addEventListener('pointermove', (e) => {
  if (e.clientY < 3) document.body.classList.add('show');
  else if (e.clientY > $('bar').offsetHeight + 8 && !combos.matches(':popover-open')) document.body.classList.remove('show');
});
const reasons: Record<string, string> = {
  finished: 'Sesión finalizada.',
  peer_finished: 'La otra persona finalizó la sesión.',
  idle: 'La sesión se cerró por inactividad.',
  max_duration: 'La sesión alcanzó su duración máxima.',
  lost: 'Se perdió la conexión.',
};
function state(s: ViewerState) {
  if (ended) return;
  control = s.control && !s.ended;
  if (!control) ax = ay = 0;
  keys.hidden = !control;
  $('switch').hidden = !s.admin || !!s.ended;
  $('files').hidden = !s.files || !!s.ended;
  if (!s.files || s.ended) showFiles(false);
  const what = s.paused ? 'La otra persona pausó el control' : s.control ? 'Ver y controlar' : 'Solo ver';
  $('info').textContent = [what, s.route, s.ms > 0 && `${s.ms.toFixed(1)} ms`].filter(Boolean).join(' · ');
  applyCursor();
  pointer();
  grab();
  if (s.ended) {
    ended = true;
    $('info').textContent = 'Desconectado';
    end.textContent = 'Cerrar';
    say(reasons[s.ended] ?? 'La sesión se cerró por un error.');
  }
}
const own = getCurrentWebviewWindow();
await own.listen<Monitor[]>('pantallas', (e) => monitors(e.payload));
await own.listen('barra', () => { keep(true); document.body.classList.add('show'); size.focus(); });
await own.listen<ViewerState>('estado', (e) => state(e.payload));
await invoke('viewer_start');
pull().catch((e) => { if (!ended) say(`El visor falló: ${e}`); });
