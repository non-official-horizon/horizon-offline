//! Standalone resource preparation tool for development.

#[cfg(not(windows))]
compile_error!("This fork of horizon-prepare supports Windows only.");

fn main() -> std::process::ExitCode {
    horizon_prepare::cli::run(std::env::args_os().skip(1))
}
