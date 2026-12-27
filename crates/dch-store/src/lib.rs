//! Historial de conexiones y ajustes de este equipo, en SQLite.
//!
//! Nunca se guardan contraseñas, teclas, imágenes ni contenido de las sesiones.
#![forbid(unsafe_code)]
use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

/// Tope de entradas: un atacante que insista no puede llenar el disco.
pub const MAX_ENTRIES: u32 = 5000;
/// Los intentos iguales y seguidos se cuentan en una sola entrada.
const MERGE_SECS: i64 = 600;
/// Archivos que se anotan por sesión.
const MAX_FILES: u32 = 500;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no se pudo usar la base de datos local: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("los datos son de una versión más reciente de la aplicación")]
    Newer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Nombre que ve el otro equipo al pedir la conexión.
    pub name: String,
    /// Anunciarse en la red local para que otros encuentren el equipo por su ID.
    pub advertise: bool,
    /// Si el permiso de control aparece marcado al preguntar.
    pub offer_control: bool,
    /// Igual, para el portapapeles y para los archivos.
    pub offer_clipboard: bool,
    pub offer_files: bool,
    /// Seguir disponible junto al reloj al cerrar la ventana.
    pub background: bool,
    /// Código del servidor propio para conectar por Internet. Vacío: solo red local.
    pub server: String,
    /// 0 desactiva el cierre por inactividad.
    pub idle_minutes: u32,
    /// 0 desactiva la duración máxima.
    pub max_hours: u32,
    /// 0 conserva el historial sin fecha límite.
    pub history_days: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            name: String::new(),
            advertise: true,
            offer_control: true,
            offer_clipboard: true,
            offer_files: false,
            background: true,
            server: String::new(),
            idle_minutes: 15,
            max_hours: 12,
            history_days: 90,
        }
    }
}
impl Settings {
    /// Ajusta los valores a lo admitido, vengan de la interfaz o de un archivo alterado.
    fn clean(mut self) -> Self {
        self.name = self.name.trim().chars().take(64).collect();
        self.server = self.server.trim().chars().take(512).collect();
        self.idle_minutes = self.idle_minutes.min(24 * 60);
        self.max_hours = self.max_hours.min(24 * 30);
        self.history_days = self.history_days.min(3650);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Otro equipo se conectó a este.
    In,
    Out,
}

/// Quién estaba al otro lado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    pub id: Option<String>,
    /// Declarado por el otro equipo, sin verificar.
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub direction: Direction,
    pub peer_id: Option<String>,
    pub name: String,
    pub address: String,
    pub permissions: String,
    pub started: i64,
    /// `None` mientras la sesión sigue abierta.
    pub ended: Option<i64>,
    /// Vacío mientras la sesión sigue abierta.
    pub outcome: String,
    /// Falso si solo fue un intento.
    pub session: bool,
    pub attempts: u32,
    pub files: Vec<Transferred>,
}

/// Archivo transferido en una sesión. Solo el nombre: el contenido nunca se guarda.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transferred {
    pub name: String,
    pub size: u64,
    /// Llegó a este equipo.
    pub received: bool,
    pub ok: bool,
}

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        Self::prepare(db)
    }

    fn prepare(db: Connection) -> Result<Self, StoreError> {
        db.pragma_update(None, "foreign_keys", true)?;
        let version: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => db.execute_batch(
                "BEGIN;
                 CREATE TABLE history(
                   id INTEGER PRIMARY KEY AUTOINCREMENT, incoming INTEGER NOT NULL, peer_id TEXT,
                   name TEXT NOT NULL, address TEXT NOT NULL, permissions TEXT NOT NULL,
                   started INTEGER NOT NULL, ended INTEGER, outcome TEXT NOT NULL,
                   session INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 1);
                 CREATE TABLE settings(id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
                 PRAGMA user_version=1;
                 COMMIT;",
            )?,
            1 | 2 => {}
            _ => return Err(StoreError::Newer),
        }
        if version < 2 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE files(
                   session INTEGER NOT NULL REFERENCES history(id) ON DELETE CASCADE,
                   name TEXT NOT NULL, size INTEGER NOT NULL, received INTEGER NOT NULL, ok INTEGER NOT NULL);
                 CREATE INDEX files_session ON files(session);
                 PRAGMA user_version=2;
                 COMMIT;",
            )?;
        }
        // Si el programa se cerró de golpe, el final real no se conoce y no se inventa.
        db.execute(
            "UPDATE history SET outcome='interrupted' WHERE session=1 AND outcome=''",
            [],
        )?;
        Ok(Self(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ajustes guardados; los valores por defecto si no hay o no se pueden leer.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let raw: Option<String> = self
            .db()
            .query_row("SELECT data FROM settings", [], |r| r.get(0))
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .unwrap_or_default()
            .clean())
    }
    pub fn save_settings(&self, s: Settings) -> Result<Settings, StoreError> {
        let s = s.clean();
        let raw = serde_json::json!(s).to_string();
        self.db().execute(
            "INSERT INTO settings VALUES(1,?1) ON CONFLICT DO UPDATE SET data=?1",
            [raw],
        )?;
        Ok(s)
    }

    /// Anota el comienzo de una sesión y devuelve su número.
    pub fn start(
        &self,
        d: Direction,
        p: &Peer,
        permissions: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        let db = self.db();
        insert(&db, d, p, permissions, now, None, "", true)?;
        Ok(db.last_insert_rowid())
    }
    pub fn finish(&self, id: i64, outcome: &str, now: i64) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE history SET ended=max(?2,started), outcome=?3 WHERE id=?1 AND outcome=''",
            params![id, now, outcome],
        )?;
        Ok(())
    }
    /// Anota un archivo de una sesión.
    pub fn add_file(&self, session: i64, f: &Transferred) -> Result<(), StoreError> {
        let name: String = f
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect();
        self.db().execute(
            "INSERT INTO files SELECT ?1,?2,?3,?4,?5
             WHERE (SELECT count(*) FROM files WHERE session=?1)<?6 AND EXISTS(SELECT 1 FROM history WHERE id=?1)",
            params![session, name, f.size.min(i64::MAX as u64) as i64, f.received, f.ok, MAX_FILES],
        )?;
        Ok(())
    }
    /// Cierra lo que siga abierto al salir de la aplicación.
    pub fn finish_all(&self, outcome: &str, now: i64) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE history SET ended=max(?1,started), outcome=?2 WHERE session=1 AND outcome=''",
            params![now, outcome],
        )?;
        Ok(())
    }

    /// Anota una conexión que no llegó a ser sesión.
    pub fn attempt(
        &self,
        d: Direction,
        p: &Peer,
        outcome: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let db = self.db();
        let same = db.execute(
            "UPDATE history SET attempts=attempts+1, ended=?6 WHERE id=(
               SELECT id FROM history WHERE session=0 AND incoming=?1 AND peer_id IS ?2
                 AND address=?3 AND outcome=?4 AND ended>=?5 ORDER BY id DESC LIMIT 1)",
            params![
                d == Direction::In,
                p.id,
                p.address,
                outcome,
                now - MERGE_SECS,
                now
            ],
        )?;
        if same == 0 {
            insert(&db, d, p, "", now, Some(now), outcome, false)?;
        }
        Ok(())
    }

    /// Más reciente primero. `before` es el número de la última entrada ya mostrada.
    pub fn history(&self, before: Option<i64>, limit: u32) -> Result<Vec<Entry>, StoreError> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT id,incoming,peer_id,name,address,permissions,started,ended,outcome,session,attempts
             FROM history WHERE id<?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = q.query_map(params![before.unwrap_or(i64::MAX), limit.min(500)], entry)?;
        let mut all = rows.collect::<Result<Vec<Entry>, _>>()?;
        let mut q =
            db.prepare("SELECT name,size,received,ok FROM files WHERE session=?1 ORDER BY rowid")?;
        for e in all.iter_mut().filter(|e| e.session) {
            let files = q.query_map([e.id], |r| {
                Ok(Transferred {
                    name: r.get(0)?,
                    size: r.get::<_, i64>(1)?.max(0) as u64,
                    received: r.get(2)?,
                    ok: r.get(3)?,
                })
            })?;
            e.files = files.collect::<Result<_, _>>()?;
        }
        Ok(all)
    }
    /// Borra todo salvo las sesiones abiertas.
    pub fn clear(&self) -> Result<(), StoreError> {
        self.db().execute(
            "DELETE FROM history WHERE NOT (session=1 AND outcome='')",
            [],
        )?;
        Ok(())
    }
    /// Aplica el plazo de conservación.
    pub fn expire(&self, days: u32, now: i64) -> Result<(), StoreError> {
        if days > 0 {
            self.db().execute(
                "DELETE FROM history WHERE started<?1 AND NOT (session=1 AND outcome='')",
                [now - days as i64 * 86400],
            )?;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn insert(
    db: &Connection,
    d: Direction,
    p: &Peer,
    permissions: &str,
    started: i64,
    ended: Option<i64>,
    outcome: &str,
    session: bool,
) -> Result<(), StoreError> {
    db.execute(
        "INSERT INTO history(incoming,peer_id,name,address,permissions,started,ended,outcome,session)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            d == Direction::In,
            p.id,
            p.name,
            p.address,
            permissions,
            started,
            ended,
            outcome,
            session
        ],
    )?;
    let id = db.last_insert_rowid();
    // Los intentos sobrantes se van antes que las sesiones: una avalancha no borra lo importante.
    db.execute(
        "DELETE FROM history WHERE id IN (SELECT id FROM history WHERE id<>?1 ORDER BY session, id
           LIMIT max(0,(SELECT count(*) FROM history)-?2))",
        params![id, MAX_ENTRIES],
    )?;
    // `last_insert_rowid` no cambia al borrar.
    Ok(())
}

fn entry(r: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: r.get(0)?,
        direction: if r.get(1)? {
            Direction::In
        } else {
            Direction::Out
        },
        peer_id: r.get(2)?,
        name: r.get(3)?,
        address: r.get(4)?,
        permissions: r.get(5)?,
        started: r.get(6)?,
        ended: r.get(7)?,
        outcome: r.get(8)?,
        session: r.get(9)?,
        attempts: r.get(10)?,
        files: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mem() -> Store {
        Store::prepare(Connection::open_in_memory().unwrap()).unwrap()
    }
    fn peer(id: &str) -> Peer {
        Peer {
            id: Some(id.into()),
            name: "'; DROP TABLE history; --".into(),
            address: "10.0.0.2".into(),
        }
    }

    #[test]
    fn sesion_completa_y_corte_inesperado() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("datos.db");
        let s = Store::open(&path).unwrap();
        let a = s.start(Direction::In, &peer("1"), "ver", 100).unwrap();
        s.finish(a, "finished", 160).unwrap();
        s.finish(a, "idle", 999).unwrap();
        s.start(Direction::Out, &peer("2"), "ver", 200).unwrap();
        drop(s);
        let h = Store::open(&path).unwrap().history(None, 10).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].outcome.as_str(), h[0].ended), ("interrupted", None));
        assert_eq!((h[1].outcome.as_str(), h[1].ended), ("finished", Some(160)));
        assert_eq!(h[1].name, "'; DROP TABLE history; --");
    }

    #[test]
    fn los_intentos_repetidos_se_agrupan() {
        let s = mem();
        for t in 0..50 {
            s.attempt(Direction::In, &peer("1"), "wrong_password", t)
                .unwrap();
        }
        s.attempt(Direction::In, &peer("1"), "rate_limited", 50)
            .unwrap();
        s.attempt(Direction::In, &peer("1"), "wrong_password", 5000)
            .unwrap();
        let h = s.history(None, 10).unwrap();
        let n: Vec<_> = h.iter().map(|e| e.attempts).collect();
        assert_eq!(n, [1, 1, 50]);
    }

    #[test]
    fn una_avalancha_no_borra_las_sesiones() {
        let s = mem();
        let a = s.start(Direction::In, &peer("1"), "ver", 1).unwrap();
        s.finish(a, "finished", 2).unwrap();
        for i in 0..MAX_ENTRIES + 20 {
            s.attempt(Direction::In, &peer(&i.to_string()), "wrong_password", 10)
                .unwrap();
        }
        let n: u32 = s
            .db()
            .query_row("SELECT count(*) FROM history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, MAX_ENTRIES);
        assert_eq!(s.history(Some(a + 1), 10).unwrap().len(), 1);
    }

    #[test]
    fn borrar_y_caducar_respetan_la_sesion_abierta() {
        let s = mem();
        s.start(Direction::In, &peer("1"), "ver", 0).unwrap();
        s.attempt(Direction::Out, &peer("2"), "denied", 0).unwrap();
        s.expire(0, 86400 * 9999).unwrap();
        assert_eq!(s.history(None, 10).unwrap().len(), 2);
        s.expire(1, 86400 * 2).unwrap();
        assert_eq!(s.history(None, 10).unwrap().len(), 1);
        s.clear().unwrap();
        assert_eq!(s.history(None, 10).unwrap().len(), 1);
        s.finish_all("finished", 5).unwrap();
        s.clear().unwrap();
        assert!(s.history(None, 10).unwrap().is_empty());
    }

    #[test]
    fn archivos_de_una_sesion() {
        let s = mem();
        let a = s.start(Direction::In, &peer("1"), "ver", 1).unwrap();
        let f = Transferred {
            name: "año.pdf".into(),
            size: 5,
            received: true,
            ok: false,
        };
        for _ in 0..MAX_FILES + 5 {
            s.add_file(a, &f).unwrap();
        }
        s.add_file(999, &f).unwrap();
        let h = s.history(None, 10).unwrap();
        assert_eq!((h[0].files.len(), &h[0].files[0]), (MAX_FILES as usize, &f));
        s.finish(a, "finished", 2).unwrap();
        s.clear().unwrap();
        let n: u32 = s
            .db()
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "se borran con su sesión");
    }

    #[test]
    fn ajustes() {
        let s = mem();
        assert_eq!(s.settings().unwrap(), Settings::default());
        let got = s
            .save_settings(Settings {
                name: format!("  {}", "á".repeat(99)),
                idle_minutes: u32::MAX,
                ..Settings::default()
            })
            .unwrap();
        assert_eq!((got.name.chars().count(), got.idle_minutes), (64, 1440));
        assert_eq!(s.settings().unwrap(), got);
        // Un campo que falte toma su valor por defecto; un texto dañado, todos.
        s.db()
            .execute("UPDATE settings SET data='{\"max_hours\":3}'", [])
            .unwrap();
        assert_eq!(s.settings().unwrap().max_hours, 3);
        s.db().execute("UPDATE settings SET data='x'", []).unwrap();
        assert_eq!(s.settings().unwrap(), Settings::default());
    }

    #[test]
    fn no_abre_datos_de_una_version_futura() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA user_version=9").unwrap();
        assert!(matches!(Store::prepare(db), Err(StoreError::Newer)));
    }
}
