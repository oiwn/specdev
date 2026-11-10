mod decide;
mod http;
mod server;
mod store;
mod worker;

/// Stack for runtime threads. SurrealDB's query engine recurses deeply, and
/// unoptimized builds overflow tokio's 2 MiB default on simple queries.
const STACK: usize = 8 * 1024 * 1024;

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("{0}")]
    Decide(String),
    #[error("{0}")]
    Usage(String),
}

fn main() {
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK)
        .build()
        .map_err(|error| error.to_string().into())
        .and_then(|runtime| runtime.block_on(server::run()));
    if let Err(error) = result {
        eprintln!("specdev-server: {error}");
        std::process::exit(1);
    }
}
