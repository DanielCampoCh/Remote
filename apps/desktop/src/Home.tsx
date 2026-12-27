import { useEffect, useState, type FormEvent } from 'react';
import { duration, invoke, listen, type Nearby, type Status } from './api';

function Copy({ text, what }: { text: string; what: string }) {
  const [done, setDone] = useState('');
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setDone('Copiado');
    } catch {
      setDone('No se pudo');
    }
    setTimeout(() => setDone(''), 1600);
  };
  return <button type="button" disabled={!text} aria-label={`Copiar ${what}`} onClick={() => void copy()}>{done || 'Copiar'}</button>;
}

function useNow() {
  const [now, setNow] = useState(Date.now() / 1000);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(t);
  }, []);
  return now;
}

function ThisPc({ status }: { status?: Status }) {
  const [error, setError] = useState('');
  const id = status?.id ?? '';
  const change = () => {
    setError('');
    invoke('new_password').catch((e) => setError(String(e)));
  };
  return (
    <section aria-labelledby="own">
      <h2 id="own">Recibir ayuda</h2>
      <p className="muted">Da estos dos datos a quien vaya a ayudarte. Antes de conectar, siempre se te preguntará.</p>
      <dl className="secret id">
        <dt>Tu ID</dt>
        <dd>
          <span className="value num copyable" id="my-id">{id ? id.split(' ').map((p) => <span key={p}>{p}</span>) : '···'}</span>
          <Copy text={id} what="el ID" />
        </dd>
      </dl>
      <dl className="secret">
        <dt>Contraseña temporal</dt>
        <dd>
          <span className="value num copyable" id="my-password">{status?.password || '···'}</span>
          <button type="button" disabled={!status?.ready} onClick={change}>Cambiar</button>
          <Copy text={status?.password ?? ''} what="la contraseña" />
        </dd>
      </dl>
      <p className="muted">
        La contraseña cambia después de cada sesión.
        {status?.by_ip && status.addresses.length > 0 && <> También se puede conectar por IP: <span className="copyable num">{status.addresses.join(', ')}</span>.</>}
      </p>
      {error && <p className="error" role="alert">{error}</p>}
    </section>
  );
}

function Connect(p: { ready: boolean; target: string; onTarget(v: string): void }) {
  const [password, setPassword] = useState('');
  const [step, setStep] = useState('');
  const [error, setError] = useState('');
  useEffect(() => {
    const off = listen<string>('progreso', (e) => setStep((s) => (s ? e.payload : s)));
    return () => void off.then((f) => f());
  }, []);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (step) return;
    setError('');
    setStep('Buscando el equipo…');
    try {
      await invoke('connect', { to: p.target, password });
      setPassword('');
    } catch (x) {
      // Vacío: lo canceló el usuario.
      const t = String(x);
      setError(t && t[0]!.toUpperCase() + t.slice(1) + '.');
    }
    setStep('');
  };
  return (
    <section aria-labelledby="other">
      <h2 id="other">Ayudar a otro equipo</h2>
      <p className="muted">Pide el ID y la contraseña a la persona que está delante.</p>
      <form className="connect" onSubmit={(e) => void submit(e)}>
        <label>
          <span>ID o dirección IP</span>
          <input type="text" id="target" value={p.target} disabled={!!step} required autoComplete="off" spellCheck={false} maxLength={64} onChange={(e) => p.onTarget(e.target.value)} />
        </label>
        <label>
          <span>Contraseña</span>
          <input type="text" id="password" value={password} disabled={!!step} required autoComplete="off" spellCheck={false} maxLength={32} onChange={(e) => setPassword(e.target.value)} />
        </label>
        <div className="row">
          {step
            ? <button type="button" onClick={() => void invoke('cancel_connect')}>Cancelar</button>
            : <button type="submit" className="primary" disabled={!p.ready}>Conectar</button>}
          <p role="status" className={error ? 'error' : 'muted'}>{error || step}</p>
        </div>
      </form>
    </section>
  );
}

export function Home(p: { status?: Status; target: string; onTarget(v: string): void }) {
  const { status } = p;
  const now = useNow();
  const [near, setNear] = useState<Nearby[]>();
  const ready = !!status?.ready;
  useEffect(() => {
    if (!ready) return;
    const look = () => void invoke<Nearby[]>('nearby').then(setNear);
    look();
    const t = setInterval(look, 2000);
    return () => clearInterval(t);
  }, [ready]);
  const use = (id: string) => {
    p.onTarget(id);
    document.getElementById('password')?.focus();
  };
  return (
    <>
      <div className="head"><h1>Inicio</h1></div>
      {status?.failure && <p className="notice" role="alert">Este equipo no puede {status.service ? 'recibir ayuda' : 'conectarse'}: {status.failure}. {status.service ? 'Se vuelve a intentar solo; si sigue igual, reinicia el equipo.' : 'Cierra la aplicación y vuelve a abrirla.'}</p>}
      {status?.inbound && (
        <div className="live">
          <p><strong>{status.inbound.paused ? 'En pausa: solo ven la pantalla' : 'Están viendo este equipo'}</strong><br />
            <span className="num">ID {status.inbound.id} · {duration(now - status.inbound.started)}</span></p>
          <button type="button" onClick={() => void invoke('end_inbound')}>Finalizar</button>
        </div>
      )}
      <div className="two">
        <ThisPc status={status} />
        <Connect ready={ready} target={p.target} onTarget={p.onTarget} />
      </div>
      {!!status?.outbound.length && (
        <section className="block" aria-labelledby="open">
          <h2 id="open">Sesiones que tienes abiertas</h2>
          <ul className="list">
            {status.outbound.map((o) => (
              <li key={o.id + o.started} className="num"><strong>{o.id}</strong><span className="muted">{duration(now - o.started)}</span></li>
            ))}
          </ul>
        </section>
      )}
      <section className="block" aria-labelledby="near">
        <h2 id="near">Equipos en tu red</h2>
        {near?.length ? (
          <ul className="list">
            {near.map((n) => (
              <li key={n.id} className="num">
                <strong>{n.id}</strong><span className="muted">{n.address}</span>
                <button type="button" aria-label={`Usar el ID ${n.id}`} onClick={() => use(n.id)}>Usar este ID</button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="empty">{ready ? 'Ningún otro equipo de esta red se anuncia ahora. Para que aparezca, abre DCH Remote en él; si no sale, conecta con su IP.' : status?.failure ? 'Sin conexión a la red.' : 'Abriendo la red…'}</p>
        )}
      </section>
    </>
  );
}
