use axol::cli::AxolCLI;

fn main() {
    let cli = AxolCLI::new(std::env::args().collect());

    std::process::exit(cli.run());
}
