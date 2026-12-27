// Reúne las licencias de lo que se incluye en el instalador: casi todas exigen acompañar al programa.
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join } from 'node:path';

const texts = (dir) => readdirSync(dir)
  .filter((f) => /^(licen[cs]e|copying|notice|unlicense|copyright)/i.test(f) && statSync(join(dir, f)).isFile())
  .map((f) => readFileSync(join(dir, f), 'utf8').replace(/\r\n/g, '\n').trim());

function crates() {
  const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', 'x86_64-pc-windows-msvc'];
  const m = JSON.parse(execFileSync('cargo', args, { cwd: '../..', maxBuffer: 1 << 28 }));
  const nodes = new Map(m.resolve.nodes.map((n) => [n.id, n]));
  const seen = new Set(), todo = m.packages.filter((p) => ['dch-app', 'dch-service'].includes(p.name)).map((p) => p.id);
  while (todo.length) {
    const id = todo.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    // Lo que solo se usa para compilar o probar no va dentro del programa.
    todo.push(...nodes.get(id).deps.filter((d) => d.dep_kinds.some((k) => k.kind === null)).map((d) => d.pkg));
  }
  return m.packages.filter((p) => seen.has(p.id) && p.source)
    .map((p) => ({ name: `${p.name} ${p.version}`, license: p.license, url: p.repository, texts: texts(dirname(p.manifest_path)) }));
}
const modules = () => ['react', 'react-dom', 'scheduler', '@tauri-apps/api'].map((n) => {
  const dir = join('node_modules', n), p = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  return { name: `${n} ${p.version}`, license: p.license, url: p.repository?.url ?? p.repository, texts: texts(dir) };
});

export function notices() {
  const all = [...crates(), ...modules()], byText = new Map();
  const bad = all.filter((p) => !p.license);
  if (bad.length) throw Error('sin licencia declarada: ' + bad.map((p) => p.name).join(', '));
  for (const p of all) for (const t of p.texts) byText.set(t, [...(byText.get(t) ?? []), p.name]);
  const list = all.map((p) => `${p.name} — ${p.license}${p.url ? ' — ' + p.url : ''}`).sort();
  const body = [...byText].map(([t, who]) => `${'='.repeat(80)}\n${who.join(', ')}\n${'='.repeat(80)}\n\n${t}`);
  return ['DCH Remote incluye estos componentes de terceros.', list.join('\n'), ...body].join('\n\n') + '\n';
}
