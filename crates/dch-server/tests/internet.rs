//! Dos equipos sin ningún camino directo, que solo pueden verse a través del servidor.
#![allow(clippy::unwrap_used, clippy::panic)]
use std::{path::PathBuf, time::Duration};

use dch_client::{ConnectError, Event};
use dch_crypto::Identity;
use dch_host::{
    BoxFuture, Capture, Consent, ConsentRequest, Desktop, Gate, Host, HostConfig, InputSink,
};
use dch_server::{Listen, Options, Server};
use dch_session::Permissions;
use dch_transport::{FileStream, Node, NodeError, NodeOptions, Route, ServerCode, ServerState};
use tokio::time::timeout;

struct Yes;
impl Consent for Yes {
    async fn ask(&self, r: ConsentRequest) -> Option<Permissions> {
        Some(r.requested)
    }
}
struct Hands;
impl InputSink for Hands {
    fn move_to(&mut self, _: u16, _: u16, _: dch_media::Area) {}
    fn apply(&mut self, _: &dch_proto::Input, _: dch_media::Area) {}
    fn release_all(&mut self) {}
}
/// Sin pantalla; los archivos sí son reales.
struct Disk(PathBuf);
impl Desktop for Disk {
    fn capture(
        &self,
        _: tokio::sync::mpsc::Sender<dch_media::ScreenEvent>,
    ) -> std::io::Result<Box<dyn Capture>> {
        Err(std::io::Error::other("no se usa"))
    }
    fn input(&self) -> Box<dyn InputSink> {
        Box::new(Hands)
    }
    fn files(
        &self,
        mut s: FileStream,
        g: std::sync::Arc<Gate>,
    ) -> BoxFuture<Option<dch_files::Done>> {
        let home = self.0.clone();
        Box::pin(async move {
            let r = dch_files::serve(&mut s.rx, &mut s.tx, &home, &*g).await;
            let _ = s.tx.finish();
            let _ = s.tx.stopped().await;
            r
        })
    }
}

fn folder(n: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("dch-server-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
async fn node(code: Option<&ServerCode>) -> Node {
    let o = NodeOptions {
        advertise: false,
        discover: false,
        locator_port: None,
        relay_only: true,
        ..NodeOptions::default()
    };
    let n = Node::bind(&Identity::generate(), o).await.unwrap();
    n.set_server(code.cloned()).await;
    n
}
async fn online(n: &Node) -> bool {
    let mut s = n.server_state();
    timeout(
        Duration::from_secs(10),
        s.wait_for(|s| *s == ServerState::Online),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}

#[tokio::test(flavor = "multi_thread")]
async fn conecta_por_el_relay_y_transfiere() {
    let data = folder("datos");
    let options = |port| Options {
        data: data.clone(),
        listen: Listen::Http {
            at: ([127, 0, 0, 1], port).into(),
            url: None,
        },
        udp: 0,
    };
    let server = Server::start(options(0)).await.unwrap();
    let code = server.code().clone();
    let port = code.relay.port().unwrap();

    let (a, b) = tokio::join!(node(Some(&code)), node(Some(&code)));
    assert!(online(&a).await && online(&b).await, "no se registran");
    let id = a.id();
    let inbox = folder("llegada");
    let (host, _events) = Host::start(a, HostConfig::default(), Yes, Disk(inbox.clone()))
        .await
        .unwrap();
    let password = host.password().borrow().clone();

    // Un ID que nadie tiene y un acceso equivocado.
    let other = "999 999 999".parse().unwrap();
    assert!(matches!(
        b.find(other, Duration::from_secs(5)).await,
        Err(NodeError::Offline)
    ));
    let bad = ServerCode {
        token: "x".repeat(52),
        ..code.clone()
    };
    let thief = node(Some(&bad)).await;
    let mut s = thief.server_state();
    let r = timeout(
        Duration::from_secs(4),
        s.wait_for(|s| *s == ServerState::Online),
    )
    .await;
    assert!(r.is_err(), "el relay admitió a un desconocido");

    let t = b.find(id, Duration::from_secs(5)).await.unwrap();
    let want = Permissions::FILES_TO_HOST | Permissions::FILES_FROM_HOST;
    let wrong = dch_client::connect(&b, &t, "22222222", "B", want, |_| {}).await;
    assert!(matches!(wrong, Err(ConnectError::WrongPassword)));
    let mut s = dch_client::connect(&b, &t, &password, "B", want, |_| {})
        .await
        .unwrap();
    assert_eq!(s.route().0, Route::Relay);
    s.ping(5).await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(5), s.next()).await.unwrap(),
        Event::Pong(5)
    );

    let (src, body) = (inbox.join("origen.bin"), vec![7u8; 3_000_000]);
    std::fs::write(&src, &body).unwrap();
    let f = s.files();
    let up = f.upload(&src, ".", "copia.bin", |_, _| {});
    let at = timeout(Duration::from_secs(20), up).await.unwrap().unwrap();
    assert_eq!(std::fs::read(&at).unwrap(), body);
    let down = f.download(&at, &inbox, "vuelta.bin", |_, _| {});
    timeout(Duration::from_secs(20), down)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(inbox.join("vuelta.bin")).unwrap(), body);
    s.end();

    // El servidor se reinicia: mismos ID y código, y los equipos vuelven solos.
    server.stop().await;
    let mut st = host.node().server_state();
    timeout(
        Duration::from_secs(20),
        st.wait_for(|s| *s == ServerState::Connecting),
    )
    .await
    .unwrap()
    .unwrap();
    let server = Server::start(options(port)).await.unwrap();
    assert_eq!(*server.code(), code);
    let back = timeout(
        Duration::from_secs(40),
        st.wait_for(|s| *s == ServerState::Online),
    );
    back.await.unwrap().unwrap();
    assert_eq!(host.node().id(), id);
    // Apagarlo en los ajustes desconecta.
    host.node().set_server(None).await;
    assert_eq!(*host.node().server_state().borrow(), ServerState::Off);
    for d in [data, inbox] {
        let _ = std::fs::remove_dir_all(d);
    }
}
