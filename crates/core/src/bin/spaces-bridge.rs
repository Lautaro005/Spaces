//! `spaces-bridge`: the part of Spaces that runs inside a space's sandbox (the same as
//! `spaces __bridge`), as a small binary without the desktop app's GUI libraries.
fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|a| a.as_str()) == Some("__bridge") {
        args.remove(0);
    }
    std::process::exit(spaces_core::bridge::main(&args));
}
