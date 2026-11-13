mod code;
mod decide;
mod http;
mod server;
mod store;
mod worker;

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
        .build()
        .map_err(|error| error.to_string().into())
        .and_then(|runtime| runtime.block_on(server::run()));
    if let Err(error) = result {
        eprintln!("specdev-server: {error}");
        std::process::exit(1);
    }
}
