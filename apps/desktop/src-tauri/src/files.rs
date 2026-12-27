//! Archivos desde el visor: la página pide, pero las rutas de este equipo solo salen de los
//! selectores de Windows, de lo que se arrastra o de la carpeta de descargas.
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use dch_client::{FileError, Files, Folder};
use dch_store::Transferred;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, async_runtime::JoinHandle};
use tokio::sync::Semaphore;

use crate::state::{App, lock, logged};

/// Trabajos que se recuerdan y se muestran.
const SHOWN: usize = 200;

#[derive(Clone, Serialize)]
pub struct Job {
    id: u32,
    name: String,
    /// Hacia el otro equipo.
    send: bool,
    size: u64,
    done: u64,
    /// waiting, active, done, failed o cancelled.
    state: &'static str,
    detail: String,
}
/// Elemento que la página quiere traer.
#[derive(Deserialize)]
pub struct Wanted {
    path: String,
    name: String,
    folder: bool,
    size: u64,
}
enum Work {
    Send { local: PathBuf, folder: String },
    Get(Wanted),
}
struct Item {
    from: PathBuf,
    name: String,
    size: u64,
}

pub struct Transfers {
    files: Files,
    jobs: Mutex<Vec<(Job, Option<JoinHandle<()>>)>>,
    /// De uno en uno: varias copias a la vez solo se estorban.
    turn: Semaphore,
    /// Carpeta remota a la vista: destino de lo que se arrastre.
    folder: Mutex<String>,
    shown: Mutex<Instant>,
    /// Sesión del historial.
    row: Option<i64>,
    next: AtomicU32,
}

/// Carpeta de llegada de este equipo.
pub fn downloads(app: &AppHandle) -> Option<PathBuf> {
    let s = app.state::<App>();
    if s.custom {
        return Some(s.data.join("Descargas"));
    }
    Some(app.path().download_dir().ok()?.join("DCH Remote"))
}

impl Transfers {
    pub fn new(files: Files, row: Option<i64>) -> Arc<Self> {
        Arc::new(Self {
            files,
            jobs: Mutex::default(),
            turn: Semaphore::new(1),
            folder: Mutex::new(".".into()),
            shown: Mutex::new(Instant::now()),
            row,
            next: AtomicU32::new(1),
        })
    }

    pub async fn list(&self, path: &str) -> Result<Folder, FileError> {
        let f = self.files.list(path).await?;
        lock(&self.folder).clone_from(&f.path);
        Ok(f)
    }

    /// `soon`: puede esperar al siguiente aviso.
    fn show(&self, app: &AppHandle, label: &str, soon: bool) {
        let mut last = lock(&self.shown);
        if soon && last.elapsed() < Duration::from_millis(120) {
            return;
        }
        *last = Instant::now();
        let jobs: Vec<Job> = lock(&self.jobs).iter().map(|j| j.0.clone()).collect();
        let _ = app.emit_to(label, "archivos", jobs);
    }
    fn change(&self, id: u32, f: impl FnOnce(&mut Job)) {
        if let Some((j, _)) = lock(&self.jobs).iter_mut().find(|j| j.0.id == id) {
            f(j)
        }
    }

    pub fn send(self: &Arc<Self>, app: &AppHandle, label: &str, paths: Vec<PathBuf>) {
        let folder = lock(&self.folder).clone();
        // La lista de discos no es un destino.
        let folder = if folder.is_empty() {
            ".".into()
        } else {
            folder
        };
        for local in paths {
            let name = local.file_name().map(|n| n.to_string_lossy().into_owned());
            let work = Work::Send {
                local,
                folder: folder.clone(),
            };
            self.add(app, label, name.unwrap_or_default(), work);
        }
    }
    pub fn get(self: &Arc<Self>, app: &AppHandle, label: &str, w: Wanted) {
        self.add(app, label, w.name.clone(), Work::Get(w))
    }

    fn add(self: &Arc<Self>, app: &AppHandle, label: &str, name: String, work: Work) {
        let id = self.next.fetch_add(1, SeqCst);
        let job = Job {
            id,
            name,
            send: matches!(work, Work::Send { .. }),
            size: 0,
            done: 0,
            state: "waiting",
            detail: String::new(),
        };
        let mut jobs = lock(&self.jobs);
        if jobs.len() >= SHOWN {
            let old = jobs
                .iter()
                .position(|j| !matches!(j.0.state, "waiting" | "active"));
            match old {
                Some(i) => drop(jobs.remove(i)),
                None => return,
            }
        }
        let (t, a, l) = (self.clone(), app.clone(), label.to_owned());
        let task = tauri::async_runtime::spawn(async move { t.run(&a, &l, id, work).await });
        jobs.push((job, Some(task)));
        drop(jobs);
        self.show(app, label, false);
    }

    pub fn cancel(&self, app: &AppHandle, label: &str, id: u32) {
        if let Some((j, task)) = lock(&self.jobs).iter_mut().find(|j| j.0.id == id)
            && matches!(j.state, "waiting" | "active")
        {
            // Soltar la operación corta su flujo; lo recibido queda para continuar otra vez.
            if let Some(t) = task.take() {
                t.abort()
            }
            j.state = "cancelled";
        }
        self.show(app, label, false);
    }

    async fn items(&self, work: &Work) -> Result<Vec<Item>, FileError> {
        match work {
            Work::Send { local, .. } => Ok(dch_client::walk(local)
                .await?
                .into_iter()
                .map(|(from, name)| Item {
                    size: from.metadata().map_or(0, |m| m.len()),
                    from,
                    name,
                })
                .collect()),
            Work::Get(w) if !w.folder => Ok(vec![Item {
                from: w.path.clone().into(),
                name: w.name.clone(),
                size: w.size,
            }]),
            Work::Get(w) => {
                let found = self.files.walk(&w.path, &w.name).await?;
                Ok(found
                    .into_iter()
                    .map(|(from, name, size)| Item {
                        from: from.into(),
                        name,
                        size,
                    })
                    .collect())
            }
        }
    }

    async fn run(&self, app: &AppHandle, label: &str, id: u32, work: Work) {
        let Ok(_turn) = self.turn.acquire().await else {
            return;
        };
        self.change(id, |j| j.state = "active");
        self.show(app, label, false);
        let r = self.all(app, label, id, &work).await;
        self.change(id, |j| match r {
            Ok(detail) => {
                j.state = "done";
                j.done = j.size;
                j.detail = detail;
            }
            Err(e) => {
                j.state = "failed";
                j.detail = e;
            }
        });
        self.show(app, label, false);
        crate::state::changed(app);
    }

    async fn all(
        &self,
        app: &AppHandle,
        label: &str,
        id: u32,
        work: &Work,
    ) -> Result<String, String> {
        let home = downloads(app).ok_or("no se encuentra la carpeta de descargas")?;
        let items = self.items(work).await.map_err(|e| e.to_string())?;
        if items.is_empty() {
            return Ok("La carpeta no tiene archivos".into());
        }
        let total = items.len();
        self.change(id, |j| j.size = items.iter().map(|i| i.size).sum());
        let (mut before, mut failed, mut why) = (0, 0, String::new());
        for i in items {
            let progress = |n: u64, _| {
                self.change(id, |j| j.done = before + n);
                self.show(app, label, true);
            };
            let r = match work {
                Work::Send { folder, .. } => self
                    .files
                    .upload(&i.from, folder, &i.name, progress)
                    .await
                    .map(drop),
                Work::Get(_) => self
                    .files
                    .download(&i.from.to_string_lossy(), &home, &i.name, progress)
                    .await
                    .map(drop),
            };
            if let Some(row) = self.row {
                let t = Transferred {
                    name: i.name.clone(),
                    size: i.size,
                    received: matches!(work, Work::Get(_)),
                    ok: r.is_ok(),
                };
                logged(app.state::<App>().store.add_file(row, &t));
            }
            if let Err(e) = r {
                failed += 1;
                if why.is_empty() {
                    why = e.to_string();
                }
                if matches!(e, FileError::Lost) {
                    break;
                }
            }
            before += i.size;
        }
        match failed {
            0 => Ok(String::new()),
            _ if total == 1 => Err(why),
            n => Err(format!("{n} de {total} archivos no se copiaron: {why}")),
        }
    }
}

/// Archivos arrastrados desde el Explorador hasta un visor.
pub fn dropped(app: &AppHandle, label: &str, paths: Vec<PathBuf>) {
    let t = lock(&app.state::<App>().viewers)
        .get(label)
        .filter(|v| !v.ended)
        .map(|v| v.transfers.clone());
    if let Some(t) = t {
        let _ = app.emit_to(label, "arrastrado", ());
        t.send(app, label, paths)
    }
}

/// Abre la carpeta de llegada en el Explorador.
pub fn reveal(home: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    std::process::Command::new("explorer.exe")
        .arg(home)
        .spawn()
        .map(drop)
}
