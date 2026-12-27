import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export interface Inbound {
  id: string;
  name: string;
  permissions: string;
  control: boolean;
  pausable: boolean;
  file: string;
  paused: boolean;
  started: number;
}
export interface Status {
  service: boolean;
  ready: boolean;
  failure: string | null;
  id: string;
  password: string;
  addresses: string[];
  by_ip: boolean;
  advertised: boolean;
  server: 'off' | 'connecting' | 'online';
  inbound: Inbound | null;
  outbound: { id: string; started: number }[];
}
export interface Nearby {
  id: string;
  address: string;
}
export interface Entry {
  service: boolean;
  id: number;
  direction: 'in' | 'out';
  peer_id: string | null;
  name: string;
  address: string;
  permissions: string;
  started: number;
  ended: number | null;
  outcome: string;
  session: boolean;
  attempts: number;
  files: { name: string; size: number; received: boolean; ok: boolean }[];
}
export interface Settings {
  name: string;
  advertise: boolean;
  offer_control: boolean;
  offer_clipboard: boolean;
  offer_files: boolean;
  background: boolean;
  server: string;
  idle_minutes: number;
  max_hours: number;
  history_days: number;
}
export interface SettingsInfo {
  settings: Settings;
  own: string;
  startup: boolean | null;
  service: boolean;
}
export type Permission = 'control' | 'clipboard' | 'files' | 'admin';
export interface ConsentInfo {
  id: string;
  name: string;
  route: string;
  wants: Permission[];
  marked: Permission[];
  seconds: number;
}
export interface ViewerState {
  control: boolean;
  paused: boolean;
  files: boolean;
  admin: boolean;
  route: string;
  ms: number;
  ended: string | null;
}

export interface Monitor {
  name: string;
  width: number;
  height: number;
  primary: boolean;
  current: boolean;
}
export interface Folder {
  path: string;
  entries: { name: string; folder: boolean; size: number; modified: number }[];
}
export interface Job {
  id: number;
  name: string;
  send: boolean;
  size: number;
  done: number;
  state: 'waiting' | 'active' | 'done' | 'failed' | 'cancelled';
  detail: string;
}

export { invoke, listen };

export const outcomes: Record<string, { text: string; tone?: 'good' | 'bad' }> = {
  finished: { text: 'Finalizada aquí', tone: 'good' },
  peer_finished: { text: 'Finalizada por el otro equipo', tone: 'good' },
  idle: { text: 'Cerrada por inactividad' },
  max_duration: { text: 'Duración máxima alcanzada' },
  lost: { text: 'Conexión perdida' },
  interrupted: { text: 'Interrumpida al cerrarse la aplicación' },
  cancelled: { text: 'Cancelada por el otro equipo' },
  denied: { text: 'Rechazada' },
  consent_timeout: { text: 'Sin respuesta' },
  busy: { text: 'Equipo ocupado' },
  incompatible: { text: 'Versiones distintas' },
  wrong_password: { text: 'Contraseña incorrecta', tone: 'bad' },
  rate_limited: { text: 'Bloqueada por exceso de intentos', tone: 'bad' },
  error: { text: 'Cerrada por un error', tone: 'bad' },
};

export function size(n: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1000 && i < 4) { n /= 1024; i++; }
  return `${n.toLocaleString('es', { maximumFractionDigits: i && n < 100 ? 1 : 0 })} ${units[i]}`;
}

export function duration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h) return `${h} h ${m} min`;
  return m ? `${m} min ${s % 60} s` : `${s} s`;
}
