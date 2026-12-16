// Release builds must not spawn a console window behind the player.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    auvyrix_lib::run()
}
