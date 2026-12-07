fn main() {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    std::process::exit(appwrap_cli::run(&arguments));
}
