use std::{env, path::Path, sync::Arc};

use blkit_core::{
    attachment_store::AttachmentStore,
    runtime::{Engine, LocalStore, Registry},
    server::router_with_attachments,
};

// The generated fixture preserves BL names, helper types and expression grouping.
#[allow(clippy::all, non_snake_case, dead_code, unused_parens)]
mod compiled {
    include!(concat!(env!("OUT_DIR"), "/graph.rs"));
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--help") {
        println!(
            "usage: blkit-dev [DATABASE_FILE] [MAX_TASKS] [BIND_ADDRESS]\nDefault: blkit.db 32 127.0.0.1:3000"
        );
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    if args.len() > 4 {
        return Err("usage: blkit-dev [DATABASE_FILE] [MAX_TASKS] [BIND_ADDRESS]".into());
    }
    let database = args.get(1).map_or("blkit.db", String::as_str);
    let limit = args.get(2).map_or(Ok(32), |value| value.parse::<usize>())?;
    let bind = args.get(3).map_or("127.0.0.1:3000", String::as_str);
    let attachments = AttachmentStore::local(Path::new(database), None).await?;
    let store = LocalStore::open(Path::new(database)).await?;
    let registry = Registry::new(compiled::named_graph_definitions())?;
    let engine = Arc::new(Engine::new(registry, store, limit)?);
    engine.recover().await?;
    let listener = tokio::net::TcpListener::bind(bind).await?;
    eprintln!("blkit-dev listening on {}", listener.local_addr()?);
    axum::serve(listener, router_with_attachments(engine, attachments)).await?;
    Ok(())
}
