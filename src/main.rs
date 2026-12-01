mod cli;
mod model;
mod tui_legacy;
mod tui_modern;

fn main() {
    if let Err(error) = cli::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
