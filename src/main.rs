fn main() {
    // option_env is confined to this bin crate so a stamp change rebuilds
    // only `bob`, not the library.
    let version = option_env!("BOB_BUILD_VERSION")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(concat!(env!("CARGO_PKG_VERSION"), "+unstamped"));
    std::process::exit(bob_cli::run_bob(version));
}
