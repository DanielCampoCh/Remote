//! Localizador: "¿qué equipo hay en esta IP?". Permite conectar cuando mDNS está bloqueado.
//!
//! La respuesta no está autenticada. Falsificarla solo lleva al usuario a otro equipo, donde
//! OPAQUE falla. La respuesta nunca supera a la pregunta, para no servir como amplificador.
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use dch_crypto::{DeviceId, PublicKey};
use rand::{RngCore, rngs::OsRng};
use tokio::{net::UdpSocket, sync::watch, task::JoinHandle, time::timeout};

use crate::{NodeError, Target};

const LEN: usize = 64;
const ASK: &[u8; 6] = b"DCHL\x01\x01";
const ANSWER: &[u8; 6] = b"DCHL\x01\x02";

pub struct Locator {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}
impl Drop for Locator {
    fn drop(&mut self) {
        self.task.abort()
    }
}

impl Locator {
    pub async fn start(
        at: SocketAddr,
        key: PublicKey,
        id: watch::Receiver<DeviceId>,
        quic_port: u16,
    ) -> io::Result<Self> {
        let s = UdpSocket::bind(at).await?;
        let addr = s.local_addr()?;
        let task = tokio::spawn(async move {
            let mut buf = [0u8; LEN + 1];
            loop {
                match s.recv_from(&mut buf).await {
                    Ok((LEN, from)) => {
                        if let Some(nonce) =
                            buf.strip_prefix(ASK).and_then(|r| r.first_chunk::<8>())
                        {
                            let id = *id.borrow();
                            let mut out = [
                                ANSWER.as_slice(),
                                nonce,
                                &key,
                                &id.as_u32().to_be_bytes(),
                                &quic_port.to_be_bytes(),
                            ]
                            .concat();
                            out.resize(LEN, 0);
                            let _ = s.send_to(&out, from).await;
                        }
                    }
                    Ok(_) => {}
                    // Windows devuelve aquí errores de envíos anteriores; no son motivo para parar.
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        });
        Ok(Self { addr, task })
    }
}

fn parse(raw: &[u8], nonce: &[u8; 8], from: SocketAddr) -> Option<Target> {
    let r = raw.strip_prefix(ANSWER)?.strip_prefix(nonce)?;
    let (key, r) = r.split_first_chunk::<32>()?;
    let (id, r) = r.split_first_chunk::<4>()?;
    let (port, _) = r.split_first_chunk::<2>()?;
    let id: DeviceId = u32::from_be_bytes(*id).to_string().parse().ok()?;
    id.belongs_to(key).then(|| Target {
        key: *key,
        id,
        addrs: vec![SocketAddr::new(from.ip(), u16::from_be_bytes(*port))],
        relay: None,
    })
}

pub async fn ask(at: SocketAddr) -> Result<Target, NodeError> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    s.connect(at).await?;
    let mut nonce = [0u8; 8];
    OsRng.fill_bytes(&mut nonce);
    let mut q = [ASK.as_slice(), &nonce].concat();
    q.resize(LEN, 0);
    for _ in 0..4 {
        // Un error de puerto cerrado puede ser pasajero: se reintenta.
        let _ = s.send(&q).await;
        let got = timeout(Duration::from_millis(500), async {
            let mut buf = [0u8; LEN + 1];
            loop {
                match s.recv(&mut buf).await {
                    Ok(n) => {
                        if let Some(t) = buf.get(..n).and_then(|b| parse(b, &nonce, at)) {
                            return t;
                        }
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        })
        .await;
        if let Ok(t) = got {
            return Ok(t);
        }
    }
    Err(NodeError::NoAnswer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pregunta_y_respuesta() {
        let key = [3u8; 32];
        let id = DeviceId::derive(&key, 0);
        let l = Locator::start(
            "127.0.0.1:0".parse().unwrap(),
            key,
            watch::channel(id).1,
            5555,
        )
        .await
        .unwrap();
        let t = ask(l.addr).await.unwrap();
        assert_eq!(
            t,
            Target {
                key,
                id,
                addrs: vec!["127.0.0.1:5555".parse().unwrap()],
                relay: None
            }
        );
        let (at, addr) = (l.addr, l.addr);
        drop(l);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(matches!(ask(at).await, Err(NodeError::NoAnswer)), "{addr}");
    }

    #[test]
    fn respuesta_falsa_o_incoherente() {
        let (key, n, at) = ([3u8; 32], [1u8; 8], "10.0.0.1:1".parse().unwrap());
        let mk = |id: DeviceId, n: [u8; 8]| {
            [
                ANSWER.as_slice(),
                &n,
                &key,
                &id.as_u32().to_be_bytes(),
                &[0, 1],
            ]
            .concat()
        };
        assert!(parse(&mk(DeviceId::derive(&key, 0), n), &n, at).is_some());
        assert!(parse(&mk(DeviceId::derive(&key, 0), [2; 8]), &n, at).is_none());
        assert!(parse(&mk(DeviceId::derive(&[4; 32], 0), n), &n, at).is_none());
        assert!(parse(ANSWER, &n, at).is_none());
    }
}
