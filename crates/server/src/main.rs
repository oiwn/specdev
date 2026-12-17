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
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder.enable_all();
    // The embedded engine's futures are deep: on a worker's default 2 MiB
    // stack every store request overflows.
    #[cfg(feature = "embedded")]
    builder.thread_stack_size(32 * 1024 * 1024);
    let result = builder
        .build()
        .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })
        .and_then(|runtime| runtime.block_on(server::run()));
    if let Err(error) = result {
        eprintln!("specdev-server: {error}");
        std::process::exit(1);
    }
}
