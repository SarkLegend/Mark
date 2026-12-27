#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let Some(_instance) = mark_lib::acquire_single_instance() else {
        return;
    };
    mark_lib::run();
}
