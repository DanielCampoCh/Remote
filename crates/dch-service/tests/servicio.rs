//! Los tres procesos reales, sin privilegios y con la cuenta actual, frente a un cliente real.
//! Abre la barra roja en la pantalla durante unos segundos.
#![cfg(windows)]
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use std::{
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

use dch_client::{ConnectError, Event, Session, connect, locate};
use dch_crypto::Identity;
use dch_proto::{CloseCode, Media};
use dch_service::ipc::{self, FromApp, Status, ToApp, chosen};
use dch_session::Permissions;
use dch_store::{Settings, Store};
use dch_transport::{Node, NodeOptions};
use tokio::{net::windows::named_pipe::NamedPipeClient, time::timeout};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
    },
    core::w,
};

const S: Duration = Duration::from_secs(1);

struct Service(Child, PathBuf);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        // Los procesos hijos terminan con él, un instante después.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.1).is_ok() {
                return;
            }
            std::thread::sleep(S / 10);
        }
    }
}

fn bar() -> Option<HWND> {
    // SAFETY: texto constante.
    unsafe { FindWindowW(w!("DCHRemoteBarra"), None) }.ok()
}
async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < 10 * S, "no llegó: {what}");
        tokio::time::sleep(S / 20).await
    }
}
async fn status(app: &mut NamedPipeClient, ok: impl Fn(&Status) -> bool) -> Status {
    timeout(15 * S, async {
        loop {
            if let ToApp::Status(s) = ipc::recv(app).await.unwrap()
                && ok(&s)
            {
                return s;
            }
        }
    })
    .await
    .expect("sin estado")
}
async fn frame(s: &Session) {
    let m = s.media();
    let mut last = None;
    let got = timeout(15 * S, async {
        loop {
            match m.next().await.unwrap() {
                Media::Frame { .. } => return,
                Media::Unavailable(i) => last = Some(i),
                _ => {}
            }
        }
    })
    .await;
    assert!(got.is_ok(), "sin imagen; último aviso: {last:?}")
}

#[tokio::test(flavor = "multi_thread")]
async fn sesion_completa_por_el_servicio() {
    let dir = std::env::temp_dir().join(format!("dch-servicio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let quiet = Settings {
        advertise: false,
        ..Settings::default()
    };
    let store = Store::open(&dir.join("datos.db")).unwrap();
    store.save_settings(quiet).unwrap();
    drop(store);
    let pipe = format!("dch-prueba-{}", std::process::id());
    let child = Command::new(env!("CARGO_BIN_EXE_dch-service"))
        .arg("prueba")
        .args([dir.as_os_str(), pipe.as_ref()])
        .spawn()
        .unwrap();
    let _service = Service(child, dir.clone());

    let open = async || {
        let t = Instant::now();
        loop {
            match ipc::connect(&pipe, true).await {
                Ok(p) => return p,
                Err(e) if t.elapsed() > 15 * S => panic!("{e}"),
                Err(_) => tokio::time::sleep(S / 20).await,
            }
        }
    };
    let mut app = open().await;
    let e = ipc::connect(&pipe, false).await.unwrap_err();
    assert_eq!(
        e.kind(),
        std::io::ErrorKind::PermissionDenied,
        "no es un servicio"
    );
    ipc::send(&mut app, &FromApp::Hello).await.unwrap();
    let st = status(&mut app, |s| !s.password.is_empty()).await;
    assert!(
        st.by_ip,
        "el puerto 47110 está ocupado: cierra DCH Remote para esta prueba"
    );

    let options = NodeOptions {
        advertise: false,
        discover: false,
        locator_port: None,
        bind: None,
        relay_only: false,
    };
    let node = Node::bind(&Identity::generate(), options).await.unwrap();
    let node = std::sync::Arc::new(node);
    let target = locate(&node, "127.0.0.1").await.unwrap();
    assert_eq!(target.id.to_string(), st.id);
    let everything = Permissions::from_bits(u32::MAX);
    let dial = |password: String| {
        let (node, target) = (node.clone(), target.clone());
        tokio::spawn(async move {
            connect(&node, &target, &password, "Prueba", everything, |_| {}).await
        })
    };

    // Se pregunta en la aplicación y se concede lo marcado.
    let call = dial(st.password.clone());
    let ask = timeout(10 * S, async {
        loop {
            if let ToApp::Ask(Some(a)) = ipc::recv(&mut app).await.unwrap() {
                return a;
            }
        }
    })
    .await
    .expect("sin pregunta");
    assert_eq!(ask.name, "Prueba");
    assert!(ask.wants.contains(&"admin".into()) && !ask.marked.contains(&"admin".into()));
    let all = chosen(&["control", "clipboard", "files"].map(String::from));
    let late = FromApp::Answer(ask.number + 7, None);
    ipc::send(&mut app, &late).await.unwrap();
    let yes = FromApp::Answer(ask.number, Some(all.bits()));
    ipc::send(&mut app, &yes).await.unwrap();
    let mut s = call.await.unwrap().unwrap();
    assert_eq!(s.granted, all);

    // Imagen y barra a la vista.
    frame(&s).await;
    let shown = bar().expect("sin barra");
    // SAFETY: consulta sin punteros.
    assert!(unsafe { IsWindowVisible(shown) }.as_bool());
    timeout(5 * S, async {
        while !matches!(s.next().await, Event::Screens(l) if !l.is_empty()) {}
    })
    .await
    .expect("sin monitores");

    // Teclado: F15 no hace nada en ningún programa.
    // SAFETY: consulta sin punteros.
    let f15 = || unsafe { GetAsyncKeyState(0x7e) } < 0;
    s.key(0x66, false, true).await.unwrap();
    until("tecla pulsada", f15).await;
    s.release_all().await.unwrap();
    until("tecla suelta", || !f15()).await;

    // Portapapeles en los dos sentidos, sin tocar el de Windows.
    timeout(5 * S, async {
        while !matches!(ipc::recv(&mut app).await.unwrap(), ToApp::Watch(true)) {}
    })
    .await
    .expect("no pide vigilar el portapapeles");
    s.send_clipboard("de allá").await.unwrap();
    timeout(5 * S, async {
        while !matches!(ipc::recv(&mut app).await.unwrap(), ToApp::Clip(t) if t == "de allá") {}
    })
    .await
    .expect("sin texto");
    ipc::send(&mut app, &FromApp::Clip("de aquí".into()))
        .await
        .unwrap();
    timeout(5 * S, async {
        while !matches!(s.next().await, Event::Clipboard(t) if t == "de aquí") {}
    })
    .await
    .expect("sin texto de vuelta");

    // Archivos: los abre la aplicación, no el servicio.
    let home = dir.join("Descargas");
    let local = dir.join("informe.bin");
    let content: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
    std::fs::write(&local, &content).unwrap();
    let files = s.files();
    let up = tokio::spawn(async move { files.upload(&local, ".", "informe.bin", |_, _| {}).await });
    let (token, can) = timeout(5 * S, async {
        loop {
            if let ToApp::File {
                token,
                receive,
                send,
            } = ipc::recv(&mut app).await.unwrap()
            {
                return (token, (receive, send));
            }
        }
    })
    .await
    .expect("sin operación de archivos");
    assert_eq!(can, (true, true));
    let d = ipc::serve_file(ipc::connect(&pipe, true).await.unwrap(), token, can, &home)
        .await
        .expect("sin resultado");
    let filed = FromApp::Filed {
        token,
        name: d.name.clone(),
        size: d.size,
        received: d.received,
        ok: d.ok,
    };
    ipc::send(&mut app, &filed).await.unwrap();
    up.await.unwrap().unwrap();
    assert!(d.ok && d.received);
    assert_eq!(std::fs::read(home.join("informe.bin")).unwrap(), content);
    status(&mut app, |s| {
        s.inbound
            .as_ref()
            .is_some_and(|i| i.file.contains("informe.bin"))
    })
    .await;

    // Si alguien cierra la barra, vuelve; y desde ella se termina la sesión.
    let old = bar().unwrap();
    // SAFETY: mensajes sin punteros.
    unsafe { PostMessageW(Some(old), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    until("otra barra", || bar().is_some_and(|b| b != old)).await;
    frame(&s).await;
    // SAFETY: ídem. El 2 es el botón Finalizar.
    unsafe { PostMessageW(bar(), WM_COMMAND, WPARAM(2), LPARAM(0)) }.unwrap();
    let end = timeout(5 * S, async {
        loop {
            if let Event::Closed(c) = s.next().await {
                return c.code;
            }
        }
    });
    assert_eq!(end.await.expect("no terminó"), Some(CloseCode::Finished));
    until("barra cerrada", || bar().is_none()).await;
    let st = status(&mut app, |x| {
        x.inbound.is_none() && x.password != st.password
    })
    .await;

    ipc::send(&mut app, &FromApp::History(None)).await.unwrap();
    let rows = timeout(5 * S, async {
        loop {
            if let ToApp::History(r) = ipc::recv(&mut app).await.unwrap() {
                return r;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!((rows.len(), rows[0].files.len()), (1, 1));

    // Sin aplicación nadie puede aceptar.
    drop(app);
    tokio::time::sleep(S / 2).await;
    let r = timeout(10 * S, dial(st.password)).await.unwrap().unwrap();
    assert!(matches!(r, Err(ConnectError::Denied)), "{:?}", r.err());
    assert!(bar().is_none());
}
