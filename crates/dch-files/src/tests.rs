#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex, split};

use super::*;

struct Allow(AtomicBool, AtomicBool);
impl Gate for Allow {
    fn receive(&self) -> bool {
        self.0.load(SeqCst)
    }
    fn send(&self) -> bool {
        self.1.load(SeqCst)
    }
}
fn all() -> &'static Allow {
    Box::leak(Box::new(Allow(true.into(), true.into())))
}

struct Dir(PathBuf);
impl Dir {
    fn new(n: &str) -> Self {
        let p = std::env::temp_dir().join(format!("dch-files-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn text(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
    fn names(&self) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Ends = (ReadHalf<DuplexStream>, WriteHalf<DuplexStream>);
/// Atiende una operación en `home` y devuelve el extremo del controlador.
fn host(home: &Dir, gate: &'static Allow) -> (Ends, tokio::task::JoinHandle<Option<Done>>) {
    let (a, b) = duplex(64 * 1024);
    let home = home.0.clone();
    let t = tokio::spawn(async move {
        let (mut r, mut w) = split(b);
        serve(&mut r, &mut w, &home, gate).await
    });
    (split(a), t)
}
fn sample(n: usize) -> Vec<u8> {
    let mut x = 1u32;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

#[tokio::test]
async fn envia_y_no_sustituye() {
    let (src, dst) = (Dir::new("e1"), Dir::new("e2"));
    let data = sample(3_000_001);
    let f = src.0.join("año.bin");
    std::fs::write(&f, &data).unwrap();
    for want in ["año.bin", "año (2).bin", "año (3).bin"] {
        let ((mut r, mut w), t) = host(&dst, all());
        let at = upload(&mut r, &mut w, &f, ".", "año.bin", |_, _| {})
            .await
            .unwrap();
        assert!(at.ends_with(want), "{at}");
        assert_eq!(std::fs::read(at).unwrap(), data);
        assert!(t.await.unwrap().unwrap().ok);
    }
    // Vacío y dentro de una carpeta nueva.
    std::fs::write(&f, b"").unwrap();
    let ((mut r, mut w), _t) = host(&dst, all());
    upload(&mut r, &mut w, &f, ".", "x/y/vacío.txt", |_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(dst.0.join("x/y/vacío.txt")).unwrap(), b"");
}

#[tokio::test]
async fn se_corta_y_continua_en_ambos_sentidos() {
    let (a, b) = (Dir::new("c1"), Dir::new("c2"));
    let data = sample(6_000_000);
    let f = a.0.join("g.bin");
    std::fs::write(&f, &data).unwrap();
    for up in [true, false] {
        let ((mut r, mut w), t) = host(&b, all());
        let half = async {
            if up {
                let stop = |n, _| {
                    if n > 3_000_000 {
                        panic!("corte")
                    }
                };
                upload(&mut r, &mut w, &f, ".", "g.bin", stop)
                    .await
                    .map(drop)
            } else {
                download(
                    &mut r,
                    &mut w,
                    &f.to_string_lossy(),
                    &b.0,
                    "h.bin",
                    |n, _| {
                        if n > 3_000_000 {
                            panic!("corte")
                        }
                    },
                )
                .await
                .map(drop)
            }
        };
        // El corte se simula abandonando la operación a la mitad.
        let cut = std::panic::AssertUnwindSafe(half);
        assert!(futures_catch(cut).await);
        drop((r, w));
        let _ = t.await;
        let name = if up { "g.bin" } else { "h.bin" };
        let have = std::fs::metadata(b.0.join(format!("{name}.dchpart")))
            .unwrap()
            .len();
        assert!((1_000_000..6_000_000).contains(&have), "{have}");
        let ((mut r, mut w), _t) = host(&b, all());
        let first = AtomicU64::new(0);
        let p = |n, _| {
            let _ = first.compare_exchange(0, n, SeqCst, SeqCst);
        };
        if up {
            upload(&mut r, &mut w, &f, ".", name, p).await.unwrap();
        } else {
            download(&mut r, &mut w, &f.to_string_lossy(), &b.0, name, p)
                .await
                .unwrap();
        }
        assert!(first.load(SeqCst) > have, "empezó de nuevo");
        assert_eq!(std::fs::read(b.0.join(name)).unwrap(), data);
    }
    assert_eq!(b.names(), ["g.bin", "h.bin"]);
}

async fn futures_catch<F: Future>(f: std::panic::AssertUnwindSafe<F>) -> bool {
    use std::{panic::*, pin::pin, task::Poll};
    let mut f = pin!(f.0);
    std::future::poll_fn(
        move |cx| match catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(_) => Poll::Ready(false),
            Err(_) => Poll::Ready(true),
        },
    )
    .await
}

#[tokio::test]
async fn si_el_origen_cambio_empieza_de_nuevo() {
    let (a, b) = (Dir::new("n1"), Dir::new("n2"));
    let (f, data) = (a.0.join("g.bin"), sample(500_000));
    std::fs::write(&f, &data).unwrap();
    for old in [vec![7u8; 200_000], vec![7u8; 900_000]] {
        std::fs::write(b.0.join("g.bin.dchpart"), old).unwrap();
        let _ = std::fs::remove_file(b.0.join("g.bin"));
        let ((mut r, mut w), _t) = host(&b, all());
        upload(&mut r, &mut w, &f, ".", "g.bin", |_, _| {})
            .await
            .unwrap();
        assert_eq!(std::fs::read(b.0.join("g.bin")).unwrap(), data);
    }
}

#[tokio::test]
async fn contenido_alterado_se_descarta() {
    let b = Dir::new("x");
    let ((mut r, mut w), t) = host(&b, all());
    let offer = Offer {
        folder: ".".into(),
        name: "v.bin".into(),
        size: 4,
        ..Offer::default()
    };
    send(&mut w, Message::Put(offer)).await.unwrap();
    recv(&mut r).await.unwrap();
    send(&mut w, Message::Position(Position::default()))
        .await
        .unwrap();
    w.write_all(b"malo").await.unwrap();
    w.write_all(&[0; 32]).await.unwrap();
    w.flush().await.unwrap();
    assert!(matches!(recv(&mut r).await, Err(FileError::Remote(_))));
    assert!(!t.await.unwrap().unwrap().ok);
    assert!(b.names().is_empty());
}

#[tokio::test]
async fn permisos_y_rutas() {
    let (a, b) = (Dir::new("p1"), Dir::new("p2"));
    let f = a.0.join("a.txt");
    std::fs::write(&f, sample(2_000_000)).unwrap();
    let gate =
        |r: bool, s: bool| -> &'static Allow { Box::leak(Box::new(Allow(r.into(), s.into()))) };
    let ((mut r, mut w), _) = host(&b, gate(false, true));
    assert!(
        upload(&mut r, &mut w, &f, ".", "a.txt", |_, _| {})
            .await
            .is_err()
    );
    let ((mut r, mut w), _) = host(&b, gate(true, false));
    let text = f.to_string_lossy().into_owned();
    assert!(
        download(&mut r, &mut w, &text, &b.0, "a.txt", |_, _| {})
            .await
            .is_err()
    );
    let ((mut r, mut w), _) = host(&b, gate(false, false));
    assert!(browse(&mut r, &mut w, "").await.is_err());
    for (dir, name) in [
        (".", "../fuera.txt"),
        ("\\\\servidor\\x", "a.txt"),
        (".", "C:/a.txt"),
        (".", "nul"),
    ] {
        let ((mut r, mut w), _) = host(&b, all());
        assert!(
            upload(&mut r, &mut w, &f, dir, name, |_, _| {})
                .await
                .is_err(),
            "{dir} {name}"
        );
    }
    assert!(!b.0.parent().unwrap().join("fuera.txt").exists());
    // Retirar el permiso corta lo que está en marcha.
    let g = gate(true, true);
    let ((mut r, mut w), t) = host(&b, g);
    let off = |n, _| {
        if n > 500_000 {
            g.0.store(false, SeqCst)
        }
    };
    let e = upload(&mut r, &mut w, &f, ".", "a.txt", off)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("permiso"), "{e}");
    assert!(!t.await.unwrap().unwrap().ok && !b.0.join("a.txt").exists());
}

#[tokio::test]
async fn lista_y_recorre_carpetas() {
    let a = Dir::new("l");
    std::fs::create_dir_all(a.0.join("Sub/dos")).unwrap();
    std::fs::write(a.0.join("b.txt"), b"hola").unwrap();
    std::fs::write(a.0.join("Sub/dos/c.txt"), b"c").unwrap();
    let ((mut r, mut w), _t) = host(&a, all());
    let l = browse(&mut r, &mut w, &a.text()).await.unwrap();
    let v: Vec<_> = l
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.folder, e.size))
        .collect();
    assert_eq!(v, [("Sub", true, 0), ("b.txt", false, 4)]);
    let ((mut r, mut w), _t) = host(&a, all());
    assert!(
        browse(&mut r, &mut w, "")
            .await
            .unwrap()
            .entries
            .iter()
            .any(|e| e.name == "C:\\")
    );
    let mut n: Vec<_> = walk(&a.0).await.unwrap().into_iter().map(|x| x.1).collect();
    n.sort();
    let root = a.0.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        n,
        [format!("{root}/Sub/dos/c.txt"), format!("{root}/b.txt")]
    );
}
