#![forbid(unsafe_code)]
#[cfg(windows)]
fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        "warn,dch_service=info,dch_host=info,dch_transport=info,dch_media=info".into()
    });
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = dch_service::main() {
        tracing::error!("{e}");
        eprintln!("{e}");
        std::process::exit(1)
    }
}
#[cfg(not(windows))]
fn main() {}
