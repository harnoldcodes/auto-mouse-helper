//! Looks up the keyboard's Focus serial port in the I/O Registry. Only the lookup: the port
//! is not opened (the running app owns it).
//!
//! cargo run -p helper-macos --example focus_port [-- <vendor hex> <product hex>...]

fn main() {
    let args: Vec<u32> = std::env::args()
        .skip(1)
        .filter_map(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok())
        .collect();
    let (vendor, products) = match args.split_first() {
        Some((v, p)) if !p.is_empty() => (*v, p.to_vec()),
        _ => (0x35ef, vec![0x0010, 0x0012]),
    };
    let products_hex: Vec<String> = products.iter().map(|p| format!("{p:#06x}")).collect();
    match helper_macos::focus::find_port(vendor, &products) {
        Some(path) => println!("{vendor:#06x} {products_hex:?}: {path}"),
        None => println!("{vendor:#06x} {products_hex:?}: not found"),
    }
}
