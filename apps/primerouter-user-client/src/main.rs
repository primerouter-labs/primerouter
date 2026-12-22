fn main() -> primerouter_user_client::UserClientResult<()> {
    use primerouter_maintenance::Product;
    if let Some(outcome) = primerouter_maintenance::dispatch(Product::User) {
        eprintln!("{}", outcome.message);
        std::process::exit(if outcome.failed { 1 } else { 0 });
    }
    let _lease = primerouter_maintenance::acquire_runtime(Product::User).unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });

    if primerouter_update::run_internal_update_mode(primerouter_update::Product::UserClient) {
        return Ok(());
    }
    let result = primerouter_user_client::bootstrap::run_from_args();
    if result.is_err() {
        eprintln!("{}", primerouter_maintenance::recovery_hint(Product::User));
    }
    result
}
