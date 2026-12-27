import { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke, type ConsentInfo, type Permission } from './api';

const names: Record<Permission, string> = {
  control: 'Usar el mouse y el teclado',
  clipboard: 'Compartir el texto que se copie',
  files: 'Ver, enviar y traer archivos',
  admin: 'Ver y usar los avisos de administrador, la pantalla de bloqueo y otros usuarios',
};

function Consent() {
  const [info, setInfo] = useState<ConsentInfo>();
  const [allow, setAllow] = useState<Permission[]>([]);
  const [left, setLeft] = useState(0);
  const [armed, setArmed] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    void invoke<ConsentInfo>('consent_info').then((i) => {
      setInfo(i);
      setAllow(i.wants.filter((p) => i.marked.includes(p)));
      const end = Date.now() + i.seconds * 1000;
      setInterval(() => setLeft(Math.max(0, Math.ceil((end - Date.now()) / 1000))), 250);
      // La ventana puede aparecer mientras alguien escribe: nada se acepta por accidente.
      setTimeout(() => setArmed(true), 1000);
    });
  }, []);
  useEffect(() => title.current?.focus(), [info]);
  if (!info) return null;
  const answer = (a: Permission[] | null) => void invoke('consent_answer', { allow: a });
  const mark = (p: Permission, on: boolean) => setAllow((a) => (on ? [...a, p] : a.filter((x) => x !== p)));
  return (
    <>
      <h1 ref={title} tabIndex={-1}>¿Permitir que otro equipo se conecte a este?</h1>
      <dl>
        <dt>ID</dt><dd className="num" id="peer">{info.id}</dd>
        <dt>Dice ser</dt><dd>{info.name || 'Sin nombre'}<small>Este nombre no está comprobado. Confirma el ID con esa persona.</small></dd>
        {info.route && <><dt>Dirección</dt><dd className="num">{info.route}</dd></>}
      </dl>
      <div className="perms">
        <label><input type="checkbox" checked disabled />Ver esta pantalla</label>
        {info.wants.map((p) => (
          <label key={p}><input type="checkbox" id={p} checked={allow.includes(p)} onChange={(e) => mark(p, e.target.checked)} />{names[p]}</label>
        ))}
      </div>
      <p className="warn">Acepta solo si tú pediste ayuda. Verás una barra roja mientras dure y podrás cortar cuando quieras.</p>
      <footer>
        <span className="num" role="timer">{left > 0 && `Se rechaza en ${left} s`}</span>
        <button type="button" id="deny" onClick={() => answer(null)}>Rechazar</button>
        <button type="button" id="allow" className="primary" disabled={!armed} onClick={() => answer(allow)}>Permitir</button>
      </footer>
    </>
  );
}
createRoot(document.getElementById('root')!).render(<Consent />);
