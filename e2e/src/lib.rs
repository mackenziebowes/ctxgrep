//! Run the shipped `ctxgrep` file. The tests in `tests/` start it with [`bin`].
//!
//! The file under test is named by `CTXGREP_BIN`, read when the test runs, not when it compiles:
//! pointing the tests at a new binary rebuilds nothing.

use std::sync::OnceLock;

/// The path of the ctxgrep binary under test, from `CTXGREP_BIN`. A `&'static str`, like the
/// `env!("CARGO_BIN_EXE_ctxgrep")` it replaces.
pub fn bin() -> &'static str {
    static BIN: OnceLock<String> = OnceLock::new();
    BIN.get_or_init(|| {
        std::env::var("CTXGREP_BIN")
            .expect("CTXGREP_BIN is not set: these tests check a built binary; bin/ship.sh sets it to the artifact path")
    })
}
