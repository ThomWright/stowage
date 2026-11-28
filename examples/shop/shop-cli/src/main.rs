//! Prints the total of an order stored as JSON, read from standard input.

use std::error::Error as _;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    match shop_cli::run(io::stdin().lock(), io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Each cause in turn, so the user sees what was wrong with the order.
            eprint!("{error}");
            let mut cause = error.source();
            while let Some(error) = cause {
                eprint!(": {error}");
                cause = error.source();
            }
            eprintln!();
            ExitCode::FAILURE
        }
    }
}
