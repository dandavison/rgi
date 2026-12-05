use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let current_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rgi"));
    let host = rgi::Host {
        callback_argv: vec![current_exe.into_os_string()],
        delta_exe: PathBuf::from("delta"),
    };
    match rgi::run(std::env::args_os().skip(1), host) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(err) => {
            eprintln!("rgi: {err}");
            ExitCode::FAILURE
        }
    }
}
