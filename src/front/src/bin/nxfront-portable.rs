//! Graphical portable runner for play.py --exe. No generated code is linked.
fn main() {
    let Some(root) = std::env::var_os("NXRS_PORTABLE_GAME") else {
        eprintln!(
            "set NXRS_PORTABLE_GAME to a .nxrsgame directory and NXOS_SAVE to a scratch save"
        );
        std::process::exit(2);
    };
    std::process::exit(nxfront::portable_game(
        std::path::Path::new(&root),
        std::env::args().collect(),
    ));
}
