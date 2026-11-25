mod code;
mod database;
mod decide;
mod http;
mod mail;
mod server;
mod store;
#[cfg(test)]
mod testkit;
mod worker;

fn main() {
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })
        .and_then(|runtime| runtime.block_on(server::run()));
    if let Err(error) = result {
        eprintln!("specdev-server: {error}");
        std::process::exit(1);
    }
}
