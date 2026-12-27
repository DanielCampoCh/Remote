import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { invoke, type Settings as Values, type SettingsInfo } from './api';

function Setting(p: { title: string; help: string; children: ReactNode }) {
  return (
    <label className="setting">
      <div><strong>{p.title}</strong><p>{p.help}</p></div>
      {p.children}
    </label>
  );
}
function Choice(p: { value: number; options: [number, string][]; onChange(n: number): void }) {
  // Un valor guardado que no esté en la lista se conserva.
  const all = p.options.some(([n]) => n === p.value) ? p.options : [...p.options, [p.value, String(p.value)] as [number, string]];
  return (
    <select value={p.value} onChange={(e) => p.onChange(Number(e.target.value))}>
      {all.map(([n, t]) => <option key={n} value={n}>{t}</option>)}
    </select>
  );
}

export function Settings() {
  const [v, setV] = useState<Values>();
  const [own, setOwn] = useState('');
  const [startup, setStartup] = useState<boolean | null>(null);
  const [service, setService] = useState(false);
  const [note, setNote] = useState('');
  const [error, setError] = useState('');
  useEffect(() => {
    invoke<SettingsInfo>('get_settings').then((i) => { setV(i.settings); setOwn(i.own); setStartup(i.startup); setService(i.service); }).catch((e) => setError(String(e)));
  }, []);
  const set = (part: Partial<Values>) => { setV((o) => o && { ...o, ...part }); setNote(''); };
  const save = (e: FormEvent) => {
    e.preventDefault();
    setError('');
    invoke<Values>('save_settings', { settings: v, startup }).then((s) => { setV(s); setNote('Guardado'); }).catch((x) => {
      const t = String(x);
      setError(t[0]!.toUpperCase() + t.slice(1) + '.');
    });
  };
  return (
    <>
      <div className="head"><h1>Ajustes</h1></div>
      {error && <p className="notice" role="alert">{error}</p>}
      {v && (
        <form className="settings" onSubmit={save}>
          <Setting title="Nombre de este equipo" help="Lo ve la otra persona cuando pides conectarte.">
            <input type="text" id="name" value={v.name} placeholder={own} maxLength={64} onChange={(e) => set({ name: e.target.value })} />
          </Setting>
          <Setting title="Anunciarse en la red local" help="Permite que otros equipos te encuentren por tu ID. Si lo apagas, tendrán que escribir tu IP.">
            <input type="checkbox" id="advertise" checked={v.advertise} onChange={(e) => set({ advertise: e.target.checked })} />
          </Setting>
          <Setting title="Servidor para Internet" help="Pega el código que muestra tu servidor. Los dos equipos deben usar el mismo. Vacío: solo funciona en tu red.">
            <input type="text" id="server" value={v.server} placeholder="Sin servidor" maxLength={512} spellCheck={false} autoComplete="off" onChange={(e) => set({ server: e.target.value })} />
          </Setting>
          {service && <div className="setting" id="service"><div><strong>Servicio de Windows</strong><p>Este equipo recibe ayuda mediante un servicio de Windows: arranca con el equipo y mantiene la conexión al cambiar de usuario. Los ajustes de recepción valen para todos sus usuarios.</p></div></div>}
          {startup !== null && (
            <Setting title="Abrir al iniciar Windows" help="Arranca junto al reloj, sin mostrar la ventana, cuando entras en tu cuenta.">
              <input type="checkbox" id="startup" checked={startup} onChange={(e) => { setStartup(e.target.checked); setNote(''); }} />
            </Setting>
          )}
          <Setting title="Seguir disponible al cerrar la ventana" help={service ? 'El programa queda junto al reloj para poder preguntarte. Si sales del todo, nadie podrá conectarse hasta que lo abras.' : 'El programa queda junto al reloj. Para salir del todo, usa el menú de ese icono.'}>
            <input type="checkbox" id="background" checked={v.background} onChange={(e) => set({ background: e.target.checked })} />
          </Setting>
          <Setting title="Proponer mouse y teclado al aceptar" help="Marca de antemano el permiso de control en la pregunta. Podrás quitarlo cada vez.">
            <input type="checkbox" id="offer" checked={v.offer_control} onChange={(e) => set({ offer_control: e.target.checked })} />
          </Setting>
          <Setting title="Proponer compartir lo copiado" help="El texto que se copie en un equipo se podrá pegar en el otro. Lo que copian los gestores de contraseñas no se envía.">
            <input type="checkbox" id="offer-clipboard" checked={v.offer_clipboard} onChange={(e) => set({ offer_clipboard: e.target.checked })} />
          </Setting>
          <Setting title="Proponer el paso de archivos" help="Quien te ayude podrá ver tus carpetas, enviarte archivos y llevarse copias.">
            <input type="checkbox" id="offer-files" checked={v.offer_files} onChange={(e) => set({ offer_files: e.target.checked })} />
          </Setting>
          <Setting title="Cerrar por inactividad" help="Finaliza la sesión si quien ayuda no usa el mouse ni el teclado. Vale desde la próxima sesión.">
            <Choice value={v.idle_minutes} onChange={(n) => set({ idle_minutes: n })} options={[[5, '5 minutos'], [15, '15 minutos'], [30, '30 minutos'], [60, '1 hora'], [0, 'Nunca']]} />
          </Setting>
          <Setting title="Duración máxima" help="Finaliza la sesión al llegar a este tiempo. Vale desde la próxima sesión.">
            <Choice value={v.max_hours} onChange={(n) => set({ max_hours: n })} options={[[1, '1 hora'], [4, '4 horas'], [12, '12 horas'], [24, '24 horas'], [0, 'Sin límite']]} />
          </Setting>
          <Setting title="Conservar el historial" help="Las conexiones más antiguas se borran al guardar y cada vez que abres la aplicación.">
            <Choice value={v.history_days} onChange={(n) => set({ history_days: n })} options={[[30, '30 días'], [90, '90 días'], [365, '1 año'], [0, 'Siempre']]} />
          </Setting>
          <div className="save">
            <span role="status" className="muted">{note}</span>
            <button type="submit" className="primary">Guardar</button>
          </div>
        </form>
      )}
    </>
  );
}
