mod decide;
mod output;
mod project;
mod server;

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
        eprintln!("{error}");
        std::process::exit(1);
    }
}
