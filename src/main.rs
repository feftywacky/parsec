mod model;
mod num;
#[cfg(test)]
mod tests;
mod ui;
mod venue;

use std::path::PathBuf;

const USAGE: &str = "usage: parsec [--testnet] [--keystore=PATH]

Runs against mainnet by default; pass --testnet for testnet. Signing in happens in
the app: it prompts to connect an account on first run, and for the keystore
passphrase after that. --keystore overrides ~/.parsec/keystore-<network>.json.
";

/// A core dump of this process could contain the unlocked agent key; PARSEC_ALLOW_CORE=1 keeps them.
fn suppress_core_dumps() {
    if std::env::var("PARSEC_ALLOW_CORE").is_ok_and(|v| v.starts_with('1')) {
        return;
    }
    let limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) };
}

fn main() {
    suppress_core_dumps();
    let mut mainnet = true;
    let mut keystore = None;
    for arg in std::env::args().skip(1) {
        if arg == "--testnet" {
            mainnet = false;
        } else if let Some(path) = arg.strip_prefix("--keystore=").filter(|p| !p.is_empty()) {
            keystore = Some(PathBuf::from(path));
        } else {
            let help = arg == "--help" || arg == "-h";
            if !help {
                eprintln!("parsec: unrecognized argument '{arg}'");
            }
            eprint!("{USAGE}");
            std::process::exit(if help { 0 } else { 2 });
        }
    }
    ui::run(mainnet, keystore.unwrap_or_else(|| venue::default_keystore_path(mainnet)));
}
