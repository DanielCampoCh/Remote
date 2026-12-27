//! Descubrimiento por mDNS. Los anuncios no están autenticados: solo sirven para localizar.
//!
//! Se usa en **todas** las interfaces IPv4 activas. Windows, por defecto, elige una sola según su
//! métrica, y un adaptador virtual (VirtualBox, VPN) puede ganarle al Wi-Fi.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use data_encoding::BASE32_NOPAD;
use dch_crypto::{DeviceId, PublicKey};
use iroh::Endpoint;
use swarm_discovery::{Discoverer, DropGuard, IpClass};
use tokio::{runtime::Handle, sync::watch, task::JoinHandle};

use crate::Target;

const SERVICE: &str = "dchremote";
const TXT_KEY: &str = "user-data";
const PREFIX: &str = "dch1;id=";
/// Cada cuánto se comprueba si cambiaron las redes del equipo.
const REFRESH: Duration = Duration::from_secs(2);
/// Topes frente a anuncios masivos.
const MAX_PEERS: usize = 512;
const MAX_ADDRS: usize = 16;

fn announce(id: DeviceId) -> String {
    format!("{PREFIX}{}", id.as_u32())
}

fn parse(data: &str, key: &PublicKey) -> Option<DeviceId> {
    let id: DeviceId = data.strip_prefix(PREFIX)?.split(';').next()?.parse().ok()?;
    id.belongs_to(key).then_some(id)
}

fn encode_key(key: &PublicKey) -> String {
    BASE32_NOPAD.encode(key).to_ascii_lowercase()
}

fn decode_key(s: &str) -> Option<PublicKey> {
    let raw = BASE32_NOPAD
        .decode(s.to_ascii_uppercase().as_bytes())
        .ok()?;
    raw.try_into().ok()
}

/// Interfaces por las que preguntar y anunciarse.
fn interfaces(addrs: &BTreeSet<SocketAddr>) -> BTreeSet<Ipv4Addr> {
    addrs
        .iter()
        .filter_map(|a| match a.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        })
        .collect()
}

type Map = Arc<Mutex<HashMap<PublicKey, Target>>>;

pub struct Discovery {
    map: Map,
    advertise: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Discovery {
    pub fn start(
        ep: &Endpoint,
        id: watch::Receiver<DeviceId>,
        advertise: bool,
        discover: bool,
    ) -> Result<Self, Box<swarm_discovery::SpawnError>> {
        let me = *ep.id().as_bytes();
        let map = Map::default();
        let out = map.clone();
        let guard = Discoverer::new_interactive(SERVICE.into(), encode_key(&me))
            .with_ip_class(IpClass::Auto)
            .with_callback(move |name, peer| {
                let Some(key) = decode_key(name).filter(|k| discover && *k != me) else {
                    return;
                };
                let mut m = out.lock().unwrap_or_else(PoisonError::into_inner);
                if peer.is_expiry() {
                    m.remove(&key);
                    return;
                }
                let id = peer.txt_attribute(TXT_KEY).flatten();
                let Some(id) = id.and_then(|d| parse(d, &key)) else {
                    return;
                };
                if m.len() < MAX_PEERS || m.contains_key(&key) {
                    let addrs = peer.addrs().iter().take(MAX_ADDRS);
                    let addrs = addrs
                        .map(|(ip, port)| SocketAddr::new(*ip, *port))
                        .collect();
                    m.insert(
                        key,
                        Target {
                            key,
                            id,
                            addrs,
                            relay: None,
                        },
                    );
                }
            })
            .spawn(&Handle::current())
            .map_err(Box::new)?;
        let (advertise, rx) = watch::channel(advertise);
        let task = tokio::spawn(follow_networks(ep.clone(), guard, id, rx));
        Ok(Self {
            map,
            advertise,
            task,
        })
    }

    /// Empieza o deja de anunciar este equipo.
    pub fn set_advertise(&self, on: bool) {
        // Reanunciarse sin necesidad haría desaparecer el equipo un momento.
        self.advertise
            .send_if_modified(|v| std::mem::replace(v, on) != on);
    }

    pub fn list(&self) -> Vec<Target> {
        let m = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        m.values().cloned().collect()
    }
}
impl Drop for Discovery {
    fn drop(&mut self) {
        self.task.abort()
    }
}

/// Mantiene al día las interfaces y las direcciones anunciadas (cambio de Wi-Fi, cable, VPN).
async fn follow_networks(
    ep: Endpoint,
    guard: DropGuard,
    mut id: watch::Receiver<DeviceId>,
    mut advertise: watch::Receiver<bool>,
) {
    let mut shown = false;
    let mut known = BTreeSet::new();
    let mut joined = BTreeSet::new();
    loop {
        let now: BTreeSet<SocketAddr> = ep.addr().ip_addrs().copied().collect();
        let on = *advertise.borrow_and_update();
        let renamed = id.has_changed().unwrap_or(false);
        let text = announce(*id.borrow_and_update());
        if now != known || on != shown || renamed {
            let next = interfaces(&now);
            joined
                .difference(&next)
                .for_each(|ip| guard.remove_interface_v4(*ip));
            next.difference(&joined)
                .for_each(|ip| guard.add_interface_v4(*ip));
            if on || shown {
                guard.remove_all();
            }
            if on {
                let mut ports: BTreeMap<u16, Vec<IpAddr>> = BTreeMap::new();
                for a in &now {
                    ports.entry(a.port()).or_default().push(a.ip());
                }
                ports
                    .into_iter()
                    .for_each(|(port, ips)| guard.add(port, ips));
                // Después de `remove_all`, que también borra el texto con el ID.
                if let Err(e) = guard.set_txt_attribute(TXT_KEY.into(), Some(text.clone())) {
                    tracing::warn!("anuncio sin ID: {e}");
                }
            }
            (known, joined, shown) = (now, next, on);
        }
        // Las direcciones tardan un instante en conocerse tras arrancar.
        let wait = if known.is_empty() {
            REFRESH / 20
        } else {
            REFRESH
        };
        // Si se soltó el emisor, la tarea está a punto de cancelarse.
        let _ = tokio::time::timeout(wait, advertise.changed()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usa_todas_las_interfaces_ipv4() {
        let addrs = [
            "192.168.56.1:9",
            "192.168.80.21:9",
            "127.0.0.1:9",
            "[fe80::1]:9",
        ];
        let got = interfaces(&addrs.iter().map(|a| a.parse().unwrap()).collect());
        let want = [[192, 168, 56, 1], [192, 168, 80, 21]].map(Ipv4Addr::from);
        assert_eq!(got, want.into());
    }

    #[test]
    fn la_clave_se_codifica_y_recupera() {
        assert_eq!(decode_key(&encode_key(&[9; 32])), Some([9; 32]));
        assert_eq!(decode_key("no es una clave"), None);
    }

    #[test]
    fn descarta_anuncios_incoherentes() {
        let (key, other) = ([5u8; 32], [6u8; 32]);
        let text = announce(DeviceId::derive(&key, 0));
        assert!(parse(&text, &key).is_some());
        assert!(parse(&text, &other).is_none());
        for s in ["", "dch1;id=", "dch1;id=abc", "otro"] {
            assert!(parse(s, &key).is_none())
        }
    }
}
