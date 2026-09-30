//! Compares two Hylla data directories table by table and row by row, and
//! prints every difference.
//!
//! Run it on COPIES: `compare_data_dirs <old-data-dir> <new-data-dir>`. Both
//! sides are opened read-only. Exit status 0 = identical, 1 = differences
//! (each printed), 2 = something could not be read: a whole side (nothing is
//! printed but the error), or a table or a value (everything that was read
//! is still printed, the unreadable parts named among the differences).

use std::path::Path;
use std::process::ExitCode;

use hylla_test_support::data_compare::compare_data_dirs;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [old, new] = args.as_slice() else {
        eprintln!("usage: compare_data_dirs <old-data-dir> <new-data-dir>");
        return ExitCode::from(2);
    };
    match compare_data_dirs(Path::new(old), Path::new(new)).await {
        Ok(comparison) => {
            println!("{comparison}");
            if comparison.unreadable().next().is_some() {
                ExitCode::from(2)
            } else if comparison.is_identical() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            eprintln!("could not compare: {error}");
            ExitCode::from(2)
        }
    }
}
