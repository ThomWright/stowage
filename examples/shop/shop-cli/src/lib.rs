//! Prints the total of an order stored as JSON.
//!
//! The binary runs [`run`] on standard input and output. It's a library too, so that tests can
//! run it without a subprocess.

use std::io::{self, Read, Write};

/// Why the CLI failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The input couldn't be read.
    #[error("couldn't read the order")]
    Read(#[source] io::Error),
    /// The input isn't a valid order.
    #[error("invalid input")]
    InvalidOrder(#[from] shop_repository::ReadError),
    /// The total couldn't be written.
    #[error("couldn't write the total")]
    Write(#[source] io::Error),
}

/// Reads an order as JSON from `input`, and writes its total in pounds to `output`.
pub fn run(mut input: impl Read, mut output: impl Write) -> Result<(), Error> {
    let mut json = String::new();
    input.read_to_string(&mut json).map_err(Error::Read)?;
    let total = shop_repository::from_json(&json)?.total();
    writeln!(output, "£{}.{:02}", total / 100, total % 100).map_err(Error::Write)
}
