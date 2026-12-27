import { invoke, listen, size, type Folder, type Job } from './api';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const panel = $('panel'), toggle = $<HTMLButtonElement>('files'), list = $('list'), jobs = $('jobs'), problem = $('problem');
let path = '.', turn = 0;

function make<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = ''): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.textContent = text;
  e.className = cls;
  return e;
}
function button(text: string, label: string, run: () => void) {
  const b = make('button', text);
  b.type = 'button';
  b.setAttribute('aria-label', label);
  b.onclick = run;
  return b;
}
function fail(e: unknown) {
  const t = String(e);
  problem.textContent = t ? t[0]!.toUpperCase() + t.slice(1) + '.' : '';
  problem.hidden = !t;
}

async function open(to: string) {
  const mine = ++turn;
  fail('');
  try {
    const f = await invoke<Folder>('viewer_files', { path: to });
    if (mine !== turn) return;
    path = f.path;
    $('where').textContent = path ? `\u200e${path}` : 'Discos del otro equipo';
    $('where').title = path;
    $<HTMLButtonElement>('up').disabled = !path;
    list.replaceChildren(...f.entries.map((e) => {
      const at = path ? `${path.replace(/\\$/, '')}\\${e.name}` : e.name;
      const li = make('li');
      const name = e.folder ? button(e.name, `Abrir la carpeta ${e.name}`, () => void open(at)) : make('span', e.name);
      name.classList.add('name');
      name.title = e.name;
      if (e.folder) name.classList.add('folder');
      li.append(name, make('small', e.folder ? '' : size(e.size), 'num'));
      if (path) li.append(button('Traer', `Traer ${e.name} a este equipo`, () => {
        invoke('viewer_get', { item: { path: at, name: e.name, folder: e.folder, size: e.size } }).catch(fail);
      }));
      return li;
    }));
    if (!f.entries.length) list.append(make('li', 'Carpeta vacía', 'none'));
    list.scrollTop = 0;
  } catch (e) {
    if (mine === turn) fail(e);
  }
}
const parent = (p: string) => (/^[A-Z]:\\?$/i.test(p) ? '' : p.replace(/\\[^\\]+\\?$/, '').replace(/^([A-Z]:)$/i, '$1\\'));

export function show(on: boolean) {
  if (panel.hidden === !on) return;
  panel.hidden = !on;
  toggle.setAttribute('aria-expanded', String(on));
  if (on) void open(path);
}
const words: Record<Job['state'], string> = { waiting: 'En espera', active: '', done: 'Listo', failed: 'No se completó', cancelled: 'Cancelado' };
let finished = 0;
function draw(all: Job[]) {
  jobs.replaceChildren(...all.slice().reverse().map((j) => {
    const li = make('li'), live = j.state === 'active' || j.state === 'waiting';
    const name = make('span', j.name, 'name');
    name.title = j.name;
    const part = j.state === 'active' ? `${size(j.done)} de ${size(j.size)}` : words[j.state];
    li.append(name, make('small', `${j.send ? 'Hacia el otro equipo' : 'Hacia este equipo'} · ${[part, j.detail].filter(Boolean).join(': ')}`, j.state === 'failed' ? 'num bad' : 'num'));
    if (live) li.append(button('Cancelar', `Cancelar ${j.name}`, () => void invoke('viewer_cancel', { id: j.id }).catch(fail)));
    if (j.state === 'active') {
      const p = make('progress');
      p.max = j.size || 1;
      p.value = j.done;
      li.append(p);
    }
    return li;
  }));
  const n = all.filter((j) => j.send && j.state === 'done').length;
  // Lo recién enviado aparece en la carpeta que se está viendo.
  if (n > finished && panel.hidden === false) void open(path);
  finished = n;
}

toggle.onclick = () => show(!!panel.hidden);
$('up').onclick = () => void open(parent(path));
$('send').onclick = () => void invoke('viewer_send', { folder: false }).catch(fail);
$('send-folder').onclick = () => void invoke('viewer_send', { folder: true }).catch(fail);
$('open').onclick = () => void invoke('viewer_downloads').catch(fail);
await listen<Job[]>('archivos', (e) => draw(e.payload));
await listen('arrastrado', () => show(true));
