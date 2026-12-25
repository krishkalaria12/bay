//! The macOS app's network helper. bay-runtime's `plugin_net` starts one persistent helper per plugin generation.

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args != ["--internal-plugin-network"] {
        eprintln!("bay-plugin-network runs only as Bay's helper.");
        std::process::exit(2);
    }
    std::process::exit(i32::from(bay_plugin_network::serve().is_err()));
}
