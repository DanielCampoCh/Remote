//! S3: ¿iroh conecta en LAN sin Internet ni servidores ajenos, cancela flujos,
//! distingue directo de relay y mantiene la latencia del vídeo durante una copia?
//! Uso: `s3-iroh` lanza un host en otro proceso y mide contra él.
use std::{collections::HashMap, io::{BufRead, BufReader}, net::{IpAddr, UdpSocket}, process::{Command, Stdio}, time::{Duration, Instant}};
use anyhow::{Context, Result, ensure};
use iroh::{Endpoint, EndpointAddr, EndpointId, endpoint::{Connection, presets}};
use iroh_mdns_address_lookup::MdnsAddressLookup;

const ALPN: &[u8] = b"dch-spike/0";
const SERVICE: &str = "dchspike";

/// IP de la interfaz principal. `connect` en UDP no envía ningún paquete.
fn lan_ip() -> Result<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0")?;
    s.connect("192.0.2.1:9")?;
    Ok(s.local_addr()?.ip())
}

/// `Minimal` solo fija el proveedor criptográfico: sin DNS, Pkarr ni relays de n0.
async fn endpoint() -> Result<(Endpoint, MdnsAddressLookup)> {
    let ep = Endpoint::builder(presets::Minimal)
        .alpns(vec![ALPN.to_vec()])
        .clear_ip_transports()
        .bind_addr(format!("{}:0", lan_ip()?))?
        .bind().await?;
    let mdns = MdnsAddressLookup::builder().service_name(SERVICE).build(ep.id())?;
    ep.address_lookup()?.add(mdns.clone());
    Ok((ep, mdns))
}

async fn host() -> Result<()> {
    let (ep, _mdns) = endpoint().await?;
    println!("READY {} {}", ep.id(), ep.bound_sockets()[0]);
    while let Some(inc) = ep.accept().await {
        tokio::spawn(async move { if let Ok(c) = inc.await { serve(c).await } });
    }
    Ok(())
}

async fn serve(c: Connection) {
    let d = c.clone();
    tokio::spawn(async move { while let Ok(b) = d.read_datagram().await { let _ = d.send_datagram(b); } });
    let k = c.clone();
    tokio::spawn(async move {
        while let Ok((mut tx, _rx)) = k.accept_bi().await {
            let mut key = [0u8; 32];
            if k.export_keying_material(&mut key, b"dch-spike", b"ctx").is_ok() {
                let _ = tx.write_all(&key).await;
                let _ = tx.finish();
            }
        }
    });
    while let Ok(mut rx) = c.accept_uni().await {
        let c = c.clone();
        tokio::spawn(async move {
            let mut head = [0u8; 9];
            if rx.read_exact(&mut head).await.is_err() { return }
            let mut buf = vec![0u8; 64 * 1024];
            let ok = loop {
                match rx.read(&mut buf).await { Ok(Some(_)) => {}, Ok(None) => break true, Err(_) => break false }
            };
            match (head[0], ok) {
                (b'V', true) => head[0] = b'A',
                (b'R', false) => head[0] = b'X',
                (b'B', true) => head[0] = b'D',
                _ => return,
            }
            let _ = c.send_datagram(head.to_vec().into());
        });
    }
}

fn pct(v: &mut [f64], p: f64) -> f64 { v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * p) as usize] }
fn head(kind: u8, seq: u64) -> Vec<u8> { let mut h = vec![kind]; h.extend(seq.to_le_bytes()); h }

/// Envía vídeo a 60 FPS (~8 Mbps) y mide hasta el acuse de recepción completa.
async fn video(c: &Connection, base: u64, secs: u64, bulk: bool) -> Result<()> {
    let stop = Instant::now() + Duration::from_secs(secs);
    let bulk_task = bulk.then(|| { let c = c.clone(); tokio::spawn(async move {
        let mut tx = c.open_uni().await?; tx.set_priority(-10)?;
        tx.write_all(&head(b'B', 0)).await?;
        let (chunk, mut n) = (vec![7u8; 256 * 1024], 0u64);
        while Instant::now() < stop { tx.write_all(&chunk).await?; n += chunk.len() as u64; }
        tx.finish()?; anyhow::Ok(n)
    })});
    let (mut sent, mut lat, mut seq) = (HashMap::new(), vec![], base);
    let mut tick = tokio::time::interval(Duration::from_micros(16_667));
    while Instant::now() < stop + Duration::from_millis(500) {
        tokio::select! {
            _ = tick.tick(), if Instant::now() < stop => {
                let mut tx = c.open_uni().await?; tx.set_priority(5)?;
                sent.insert(seq, Instant::now());
                let mut f = head(b'V', seq); f.resize(17_000, 1);
                tx.write_all(&f).await?; tx.finish()?; seq += 1;
            }
            d = c.read_datagram() => { let d = d?; if d[0] == b'A' {
                let s = u64::from_le_bytes(d[1..9].try_into()?);
                if let Some(t) = sent.remove(&s) { lat.push(t.elapsed().as_secs_f64() * 1e3) }
            }}
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    }
    let mb = match bulk_task { Some(t) => t.await?? as f64 / 1e6 / secs as f64, None => 0.0 };
    println!("video bulk={bulk}: n={} sin_acuse={} p50={:.2} p95={:.2} p99={:.2} max={:.2} ms, copia={mb:.0} MB/s",
        lat.len(), sent.len(), pct(&mut lat, 0.5), pct(&mut lat, 0.95), pct(&mut lat, 0.99), pct(&mut lat, 1.0));
    ensure!(sent.is_empty(), "fotogramas sin acuse");
    Ok(())
}

async fn client(id: EndpointId, addr: std::net::SocketAddr) -> Result<()> {
    let (ep, _mdns) = endpoint().await?;
    // 1. Dirección escrita a mano.
    let t = Instant::now();
    let c = ep.connect(EndpointAddr::new(id).with_ip_addr(addr), ALPN).await?;
    println!("OK conexion por IP: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    // 2. Identidad equivocada en la misma dirección: debe fallar.
    let wrong = iroh::SecretKey::generate().public();
    let r = tokio::time::timeout(Duration::from_secs(4), ep.connect(EndpointAddr::new(wrong).with_ip_addr(addr), ALPN)).await;
    ensure!(!matches!(r, Ok(Ok(_))), "acepto una identidad falsa");
    println!("OK identidad falsa rechazada");
    // 3. Tipo de ruta.
    for p in c.paths().iter() { println!("ruta ip={} relay={} activa={} rtt={:?} {:?}", p.is_ip(), p.is_relay(), p.is_selected(), p.rtt(), p.remote_addr()); }
    ensure!(c.paths().iter().all(|p| p.is_ip()), "ruta no directa");
    // 4. Vinculación del canal, necesaria para OPAQUE.
    let (mut tx, mut rx) = c.open_bi().await?;
    tx.write_all(b"k").await?; tx.finish()?;
    let theirs = rx.read_to_end(64).await?;
    let mut ours = [0u8; 32];
    c.export_keying_material(&mut ours, b"dch-spike", b"ctx").ok().context("ekm")?;
    ensure!(theirs == ours, "claves exportadas distintas");
    println!("OK clave de canal identica en ambos extremos");
    // 5. Cancelar un flujo no debe afectar a la conexión.
    let mut tx = c.open_uni().await?;
    tx.write_all(&head(b'R', 1)).await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    tx.reset(7u32.into())?;
    let d = tokio::time::timeout(Duration::from_secs(2), c.read_datagram()).await??;
    ensure!(d[0] == b'X', "cancelacion no recibida");
    println!("OK flujo cancelado, conexion viva");
    // 6. Latencias.
    let mut rtt = vec![];
    for i in 0..500u64 {
        let t = Instant::now();
        c.send_datagram(head(b'P', i).into())?;
        tokio::time::timeout(Duration::from_secs(1), c.read_datagram()).await??;
        rtt.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!("datagrama ida y vuelta: p50={:.3} p99={:.3} ms", pct(&mut rtt, 0.5), pct(&mut rtt, 0.99));
    video(&c, 0, 5, false).await?;
    video(&c, 1_000_000, 5, true).await?;
    c.close(0u32.into(), b"fin");
    // 7. Solo con la clave pública, desde un endpoint nuevo: obliga a usar mDNS.
    let (ep2, _m2) = endpoint().await?;
    let t = Instant::now();
    match tokio::time::timeout(Duration::from_secs(10), ep2.connect(EndpointAddr::new(id), ALPN)).await {
        Ok(Ok(_)) => println!("OK conexion por mDNS: {:.0} ms", t.elapsed().as_secs_f64() * 1e3),
        Ok(Err(e)) => println!("FALLO mDNS: {e:#}"),
        Err(_) => println!("FALLO mDNS: sin respuesta en 10 s"),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).with_writer(std::io::stderr).init();
    if std::env::args().nth(1).as_deref() == Some("host") { return host().await }
    let mut child = Command::new(std::env::current_exe()?).arg("host").stdout(Stdio::piped()).spawn()?;
    println!("PIDS {} {}", std::process::id(), child.id());
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
    let p: Vec<_> = line.split_whitespace().collect();
    let r = client(p[1].parse()?, p[2].parse()?).await;
    let _ = child.kill();
    r
}
