import { StrictMode, useCallback, useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke, listen, type Status } from './api';
import { Ask } from './Ask';
import { History } from './History';
import { Home } from './Home';
import { Settings } from './Settings';

type View = 'home' | 'history' | 'settings';
const views: { id: View; label: string; icon: string }[] = [
  { id: 'home', label: 'Inicio', icon: 'M2 3h12v8H2zM6 14h4M8 11v3' },
  { id: 'history', label: 'Historial', icon: 'M8 2a6 6 0 1 1-5.6 3.8M2 2.5v3.5h3.5M8 5v3.2l2 1.3' },
  { id: 'settings', label: 'Ajustes', icon: 'M2 5h7M12 5h2M2 11h2M7 11h7M10.5 3.5v3M5.5 9.5v3' },
];

function App() {
  const [view, setView] = useState<View>('home');
  const [status, setStatus] = useState<Status>();
  const [target, setTarget] = useState('');
  const [closing, setClosing] = useState(false);

  const refresh = useCallback(() => void invoke<Status>('status').then(setStatus), []);
  useEffect(() => {
    refresh();
    const subs = [listen('cambio', refresh), listen('cerrar', () => setClosing(true))];
    return () => subs.forEach((s) => void s.then((off) => off()));
  }, [refresh]);

  const open = (id: string) => { setTarget(id); setView('home'); };
  const stay = () => { setClosing(false); void invoke('quit', { confirm: false }); };
  return (
    <>
      <aside>
        <div className="brand">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" aria-hidden="true">
            <path d="M21 10V4H3v13h7" /><path d="M13 11l8 3.4-3.4 1.4L16 19.5z" fill="currentColor" />
          </svg>
          DCH Remote
        </div>
        <nav aria-label="Secciones">
          {views.map((v) => (
            <button key={v.id} type="button" aria-current={view === v.id ? 'page' : undefined} onClick={() => setView(v.id)}>
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={v.icon} /></svg>
              {v.label}
            </button>
          ))}
        </nav>
        {status?.ready && (
          <p className="reach" id="reach">
            {status.server === 'online' ? 'Disponible por Internet con tu ID.'
              : status.server === 'connecting' ? 'Buscando tu servidor. Mientras tanto, solo funciona en esta red.'
                : status.advertised ? 'Disponible solo en esta red. Para conectar por Internet, añade tu servidor en Ajustes.' : 'No te anuncias en la red: solo pueden conectar con tu IP.'}
          </p>
        )}
      </aside>
      <main>
        {view === 'home' && <Home status={status} target={target} onTarget={setTarget} />}
        {view === 'history' && <History onConnect={open} />}
        {view === 'settings' && <Settings />}
      </main>
      {closing && (
        <Ask title="Hay una sesión abierta" action="Finalizar y salir" onNo={stay} onYes={() => void invoke('quit', { confirm: true })}>
          Si sales ahora, la sesión se corta en los dos equipos.
        </Ask>
      )}
    </>
  );
}

createRoot(document.getElementById('root')!).render(<StrictMode><App /></StrictMode>);
