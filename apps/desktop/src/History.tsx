import { useCallback, useEffect, useState } from 'react';
import { duration, invoke, listen, outcomes, size, type Entry } from './api';
import { Ask } from './Ask';

const PAGE = 50;
const when = new Intl.DateTimeFormat('es', { day: 'numeric', month: 'short', year: 'numeric' });
const hour = new Intl.DateTimeFormat('es', { hour: '2-digit', minute: '2-digit' });

function Row({ e, onConnect }: { e: Entry; onConnect(id: string): void }) {
  const date = new Date(e.started * 1000);
  const result = outcomes[e.outcome] ?? { text: e.outcome };
  const open = e.session && !e.outcome;
  return (
    <tr>
      <td className="num">{when.format(date)}<small>{hour.format(date)}</small></td>
      <td className="num">
        <span className="copyable">{e.peer_id ?? 'Desconocido'}</span>
        {e.name && <small>Dijo llamarse {e.name}</small>}
        {e.address && <small>{e.address}</small>}
      </td>
      <td>{e.direction === 'in' ? 'Hacia este equipo' : 'Desde este equipo'}{e.permissions && <small>{e.permissions}</small>}
        {e.files.length > 0 && (
          <details><summary>{e.files.length === 1 ? '1 archivo' : `${e.files.length} archivos`}</summary>
            {e.files.map((f, i) => <small key={i}><span>{f.received ? 'Recibido' : 'Enviado'}: {f.name}</span> ({f.ok ? size(f.size) : 'no se completó'})</small>)}
          </details>
        )}</td>
      <td>
        <span className={`pill ${open ? '' : result.tone ?? ''}`}>{open ? 'Abierta' : result.text}</span>
        {e.attempts > 1 && <small className="num">{e.attempts} intentos</small>}
      </td>
      <td className="r num">{e.session && e.ended ? duration(e.ended - e.started) : '–'}</td>
      <td className="r">{e.direction === 'out' && e.peer_id && <button type="button" className="link" onClick={() => onConnect(e.peer_id!)}>Conectar</button>}</td>
    </tr>
  );
}

export function History({ onConnect }: { onConnect(id: string): void }) {
  const [rows, setRows] = useState<Entry[]>();
  const [more, setMore] = useState(false);
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState('');
  const load = useCallback((shown?: Entry[]) => {
    const last = (service: boolean) => shown?.findLast((e) => e.service === service)?.id ?? null;
    invoke<Entry[]>('history', { before: last(false), beforeService: last(true) }).then((r) => {
      setRows((old) => (shown ? [...(old ?? []), ...r] : r));
      setMore(r.length === PAGE);
      setError('');
    }).catch((e) => setError(String(e)));
  }, []);
  useEffect(() => {
    load();
    const off = listen('cambio', () => load());
    return () => void off.then((f) => f());
  }, [load]);
  const clear = () => {
    setAsking(false);
    invoke('clear_history').then(() => load()).catch((e) => setError(String(e)));
  };
  return (
    <>
      <div className="head">
        <h1>Historial</h1>
        <button type="button" className="danger" disabled={!rows?.length} onClick={() => setAsking(true)}>Borrar historial</button>
      </div>
      {error && <p className="notice" role="alert">{error}</p>}
      {rows?.length ? (
        <table>
          <thead><tr><th>Fecha</th><th>Equipo</th><th>Sentido</th><th>Resultado</th><th className="r">Duración</th><th><span hidden>Acción</span></th></tr></thead>
          <tbody>{rows.map((e) => <Row key={`${e.service} ${e.id}`} e={e} onConnect={onConnect} />)}</tbody>
        </table>
      ) : rows && <p className="empty">Todavía no hay conexiones. Aquí quedarán las sesiones y los intentos, también los rechazados.</p>}
      {more && <button type="button" className="more" onClick={() => load(rows)}>Mostrar más</button>}
      {asking && (
        <Ask title="¿Borrar el historial?" action="Borrar" onNo={() => setAsking(false)} onYes={clear}>
          Se eliminan todas las conexiones anotadas en este equipo. No se puede deshacer.
        </Ask>
      )}
    </>
  );
}
