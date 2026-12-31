// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(code) = ssh_tunnel_lib::try_handle_askpass_cli() {
        std::process::exit(code);
    }
    ssh_tunnel_lib::run()
}
