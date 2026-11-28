//! ctxgrep: the command line. Everything it does is in ctxgrep-core (core/).

fn main() {
    // Stop quietly when the reader goes away (ctxgrep ... | head), as grep does.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL); }
    ctxgrep_core::run();
}
