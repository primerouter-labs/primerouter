fn main() -> std::io::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init();
    use primerouter_maintenance::Product;
    if let Some(outcome) = primerouter_maintenance::dispatch(Product::Partner) {
        eprintln!("{}", outcome.message);
        std::process::exit(if outcome.failed { 1 } else { 0 });
    }
    let _lease = primerouter_maintenance::acquire_runtime(Product::Partner)?;

    if primerouter_update::run_internal_update_mode(primerouter_update::Product::PartnerClient) {
        return Ok(());
    }
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run());
    if result.is_err() {
        eprintln!(
            "{}",
            primerouter_maintenance::recovery_hint(Product::Partner)
        );
    }
    result
}

async fn run() -> std::io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [] => primerouter_partner_client::bootstrap::run_from_env().await,
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "usage: primerouter-partner-client [maintenance reset-local-data [--lang en|zh|ru]]",
        )),
    }
}
