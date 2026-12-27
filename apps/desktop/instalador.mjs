// Crea el instalador de Windows. Uso, desde esta carpeta: npm run instalador
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { notices } from './licencias.mjs';

const target = '../../target';
// El programa se publica: no debe llevar dentro las rutas ni el usuario de quien lo compila.
// Estas opciones sustituyen a las de .cargo/config.toml, por eso se repite crt-static.
const hide = { [process.env.CARGO_HOME ?? join(homedir(), '.cargo')]: 'cargo', [resolve('../..')]: 'dch' };
const flags = ['-Ctarget-feature=+crt-static', '-Clink-arg=/PDBALTPATH:%_PDB%', ...Object.entries(hide).map(([from, to]) => `--remap-path-prefix=${from}=${to}`)];
const env = { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') };
const run = (cmd, args) => execFileSync(cmd, args, { stdio: 'inherit', env });
run('cargo', ['build', '--release', '-p', 'dch-service']);
// Copia aparte: Tauri vuelve a dejar los recursos en target/release.
mkdirSync(target + '/instalador', { recursive: true });
copyFileSync(target + '/release/dch-service.exe', target + '/instalador/dch-service.exe');
copyFileSync('../../LICENSE', target + '/instalador/LICENCIA.txt');
writeFileSync(target + '/instalador/LICENCIAS-DE-TERCEROS.txt', notices());
run(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'build', '--config', 'src-tauri/instalador.conf.json']);
const out = target + '/release/bundle/nsis';
console.log('Instalador en', readdirSync(out).filter((f) => f.endsWith('.exe')).map((f) => out.slice(6) + '/' + f).join(', '));
