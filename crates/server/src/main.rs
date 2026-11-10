mod decide;
mod http;
mod output;
mod server;
mod worker;

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("{0}")]
    Decide(String),
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    Output(String),
}

#[tokio::main]
async fn main() {
    if let Err(error) = server::run().await {
        eprintln!("specdev-server: {error}");
        std::process::exit(1);
    }
}
