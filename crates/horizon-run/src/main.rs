//! Windows entry point for the portable game, packaged as Run.exe.
#![windows_subsystem = "windows"]

use std::{
    env, io,
    os::windows::process::CommandExt,
    process::{self, Command, ExitStatus},
    ptr,
};
use windows_sys::Win32::{
    System::Threading::CREATE_NO_WINDOW,
    UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
};

fn main() {
    match launch() {
        Ok(status) if status.success() => {}
        Ok(status) => {
            show_error(&format!(
                "Horizon closed with {status}. See game\\logs\\latest.log for details."
            ));
            process::exit(status.code().unwrap_or(1));
        }
        Err(error) => {
            show_error(&format!("Could not start Horizon.\n\n{error}"));
            process::exit(1);
        }
    }
}

fn launch() -> io::Result<ExitStatus> {
    let executable = env::current_exe()?;
    let folder = executable
        .parent()
        .ok_or_else(|| io::Error::other("Could not locate the portable game folder."))?;
    if !folder.join("resources/horizon-resources.json").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Missing resources\\horizon-resources.json. Extract the entire ZIP before running the game.",
        ));
    }
    let client = folder.join("horizon-client.exe");
    Command::new(&client)
        .current_dir(folder)
        .args([
            "--resources",
            "resources",
            "--game-dir",
            "game",
            "--home",
            "game",
        ])
        .args(env::args_os().skip(1))
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", client.display())))
}

fn show_error(message: &str) {
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Horizon Portable".encode_utf16().chain([0]).collect();
    // SAFETY: Both UTF-16 strings are null-terminated and live through the call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}
