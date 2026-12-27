//! Captura la pantalla real; no guarda nada. Necesita un escritorio, por eso se pide aparte:
//! cargo test -p dch-media -- --ignored
#![cfg(windows)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use std::time::{Duration, Instant};

use dch_media::{CaptureOptions, ScreenCapture, ScreenEvent};
use tokio::{sync::mpsc, time::timeout};

/// Siguiente fotograma: (número, es clave, H.264).
async fn frame(rx: &mut mpsc::Receiver<ScreenEvent>) -> Option<(u32, bool, Vec<u8>)> {
    loop {
        match timeout(Duration::from_secs(4), rx.recv()).await {
            Ok(Some(ScreenEvent::Frame { seq, key, data, .. })) => return Some((seq, key, data)),
            Ok(Some(ScreenEvent::Unavailable(i))) => panic!("sin imagen: {i:?}"),
            Ok(Some(_)) => {}
            _ => return None,
        }
    }
}
fn has_sps(d: &[u8]) -> bool {
    d.windows(4)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & 0x1F == 7)
}

#[tokio::test]
#[ignore = "necesita un escritorio real"]
async fn captura_codifica_y_se_detiene() {
    comprueba(CaptureOptions::default()).await
}

#[tokio::test]
#[ignore = "necesita un escritorio real"]
async fn sin_tarjeta_grafica_tambien_hay_imagen() {
    let software = true;
    comprueba(CaptureOptions {
        software,
        ..CaptureOptions::default()
    })
    .await
}

/// Windows admite una sola captura de cada monitor por proceso: las pruebas se turnan.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn comprueba(options: CaptureOptions) {
    let _turn = TURN.lock().await;
    let (tx, mut rx) = mpsc::channel(8);
    let c = ScreenCapture::start(options, tx).unwrap();
    let (seq, key, data) = frame(&mut rx).await.unwrap();
    assert!(seq == 1 && key && has_sps(&data), "{seq} {key}");
    let a = c.area.get().unwrap();
    assert!(a.left == 0 && a.top == 0 && a.width > 0 && a.height > 0);
    c.pace.ack(1);
    // Aunque la pantalla esté quieta, pedir una imagen completa la produce.
    for _ in 0..3 {
        c.pace.request_key();
        let t = Instant::now();
        loop {
            let (seq, key, data) = frame(&mut rx).await.expect("no llegó la imagen completa");
            c.pace.ack(seq);
            if key {
                assert!(has_sps(&data));
                break;
            }
        }
        println!("imagen completa en {:?}", t.elapsed());
    }
    drop(c);
    let end = timeout(Duration::from_secs(3), async {
        while rx.recv().await.is_some() {}
    });
    assert!(end.await.is_ok(), "la captura siguió tras soltarla");
}
