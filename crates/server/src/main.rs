mod code;
mod database;
mod decide;
mod events;
mod export;
mod http;
mod mail;
mod project;
mod server;
mod store;
mod task;
mod telemetry;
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
