//! Usa la red local real, por eso no se ejecuta por defecto:
//! `cargo test -p dch-transport --test mdns -- --ignored`
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use dch_crypto::Identity;
use dch_transport::{Node, NodeError, NodeOptions};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita una red local con multidifusión"]
async fn encuentra_por_id_y_por_direccion() {
    let (ia, ib) = (Identity::generate(), Identity::generate());
    let a = Node::bind(
        &ia,
        NodeOptions {
            locator_port: Some(0),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let b = Node::bind(
        &ib,
        NodeOptions {
            advertise: false,
            locator_port: None,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let t = b.find(a.id(), Duration::from_secs(10)).await.unwrap();
    assert_eq!(t.key, a.key());
    let (link, _held) = tokio::join!(b.connect(&t), async {
        a.accept().await.unwrap().establish().await.unwrap()
    });
    assert_eq!(link.unwrap().remote_key(), a.key());
    // Quien no se anuncia no aparece.
    assert!(matches!(
        a.find(b.id(), Duration::from_secs(3)).await,
        Err(NodeError::NotFound)
    ));
    // Solo con la dirección.
    let port = a.locator().unwrap().port();
    assert_eq!(
        b.locate(([127, 0, 0, 1], port).into()).await.unwrap().key,
        a.key()
    );
}

/// Dejar de anunciarse surte efecto de verdad y se puede volver a activar.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "usa la red real"]
async fn el_anuncio_se_puede_apagar() {
    let quiet = NodeOptions {
        advertise: false,
        locator_port: None,
        ..Default::default()
    };
    let a = Node::bind(&Identity::generate(), quiet).await.unwrap();
    let find = async |wait| {
        let b = Node::bind(&Identity::generate(), quiet).await.unwrap();
        let r = b.find(a.id(), Duration::from_secs(wait)).await.is_ok();
        b.close().await;
        r
    };
    assert!(!find(3).await, "se anunció sin permiso");
    a.set_advertise(true);
    assert!(find(8).await, "no se anunció");
    a.set_advertise(false);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!find(3).await, "siguió anunciándose");
}
