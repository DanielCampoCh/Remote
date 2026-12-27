//! S2: ¿WebCodecs en WebView2 devuelve cada fotograma sin retenerlo?
//! Uso: s2-webcodecs <flujo.bin generado por s1-capture> <fps>
use std::{borrow::Cow, time::{Duration, Instant}};
use tao::{event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoopBuilder}, window::WindowBuilder};
use wry::{WebViewBuilder, http::Response};

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("falta el flujo");
    let fps: u32 = std::env::args().nth(2).expect("faltan los fps").parse()?;
    let data = std::fs::read(path)?;
    let mut frames = vec![];
    let mut o = 0;
    while o + 8 <= data.len() { let n = u32::from_le_bytes(data[o..o + 4].try_into()?) as usize; frames.push(data[o + 4..o + 8 + n].to_vec()); o += 8 + n; }
    println!("fotogramas: {}, WebView2: {}", frames.len(), wry::webview_version()?);
    let page = include_str!("page.html").replace("__N__", &frames.len().to_string()).replace("__FPS__", &fps.to_string());
    let el = EventLoopBuilder::<bool>::with_user_event().build();
    let proxy = el.create_proxy();
    let win = WindowBuilder::new().with_title("DCH - prueba S2 (se cierra sola)").with_inner_size(tao::dpi::LogicalSize::new(960.0, 560.0)).build(&el)?;
    let _wv = WebViewBuilder::new()
        .with_custom_protocol("dch".into(), move |_, req| {
            let p = req.uri().path().trim_matches('/').to_string();
            let (ct, body): (&str, Vec<u8>) = match p.parse::<usize>() { Ok(i) if i < frames.len() => ("application/octet-stream", frames[i].clone()), _ => ("text/html; charset=utf-8", page.clone().into_bytes()) };
            Response::builder().header("Content-Type", ct).header("Cache-Control", "no-store").body(Cow::from(body)).unwrap()
        })
        .with_ipc_handler(move |r| { let b = r.body(); if b == "FIN" { let _ = proxy.send_event(true); } else { println!("{b}"); } })
        .with_url("dch://localhost/")
        .build(&win)?;
    let limit = Instant::now() + Duration::from_secs(60);
    el.run(move |ev, _, cf| {
        *cf = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
        match ev {
            Event::UserEvent(_) => *cf = ControlFlow::Exit,
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => { println!("cerrada antes de terminar"); *cf = ControlFlow::ExitWithCode(2) }
            _ if Instant::now() > limit => { println!("FALLO: tiempo agotado"); *cf = ControlFlow::ExitWithCode(3) }
            _ => {}
        }
    });
}
