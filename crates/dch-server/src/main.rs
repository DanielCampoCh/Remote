#![forbid(unsafe_code)]
use std::path::PathBuf;

use dch_server::{Listen, Options, Res, Server};

const HELP: &str = "Servidor de DCH Remote: permite conectar equipos por Internet.

  dch-server --datos CARPETA --dominio relay.ejemplo.com [--correo tu@correo]
      Puertos: 80 y 443 TCP; 7842 y 47111 UDP. El dominio debe apuntar a este servidor.

  dch-server --datos CARPETA --http 0.0.0.0:8080 [--url http://IP:8080]
      Sin TLS, para pruebas en la red local.

  Opción común: --udp PUERTO (47111 por defecto)";

fn options() -> Res<Options> {
    let mut a = std::env::args().skip(1);
    let (mut data, mut domain, mut email, mut http, mut url, mut udp) =
        (None, None, None, None, None, 47111);
    while let Some(k) = a.next() {
        let mut v = || a.next().ok_or(format!("falta el valor de {k}"));
        match k.as_str() {
            "--datos" => data = Some(PathBuf::from(v()?)),
            "--dominio" => domain = Some(v()?),
            "--correo" => email = Some(v()?),
            "--http" => http = Some(v()?.parse()?),
            "--url" => url = Some(v()?),
            "--udp" => udp = v()?.parse()?,
            _ => return Err(HELP.into()),
        }
    }
    let listen = match (domain, http) {
        (Some(name), None) => Listen::Domain { name, email },
        (None, Some(at)) => Listen::Http { at, url },
        _ => return Err(HELP.into()),
    };
    Ok(Options {
        data: data.ok_or(HELP)?,
        listen,
        udp,
    })
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut t) = signal(SignalKind::terminate()) {
            tokio::select! { _ = t.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "warn,dch_server=info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    let run = async {
        let s = Server::start(options()?).await?;
        println!("Servidor en marcha. Código para los ajustes de cada equipo (no lo publique):\n");
        println!("{}\n", s.code());
        stop_signal().await;
        s.stop().await;
        Res::Ok(())
    };
    if let Err(e) = run.await {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
