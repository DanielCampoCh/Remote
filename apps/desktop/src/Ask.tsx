import { useEffect, useRef, type ReactNode } from 'react';

/** Diálogo modal: atrapa el foco y se cierra con Escape. */
export function Ask(p: { title: string; children: ReactNode; action: string; onYes(): void; onNo(): void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog ref={ref} aria-labelledby="ask" onCancel={(e) => { e.preventDefault(); p.onNo(); }}>
      <h2 id="ask">{p.title}</h2>
      <p>{p.children}</p>
      <div>
        <button type="button" autoFocus onClick={p.onNo}>Cancelar</button>
        <button type="button" className="danger" onClick={p.onYes}>{p.action}</button>
      </div>
    </dialog>
  );
}
