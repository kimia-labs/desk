fn main() {
    // Baked in via option_env! in lib.rs; rebuild when it changes.
    println!("cargo:rerun-if-env-changed=HELIUS_RPC_URL");
    println!("cargo:rerun-if-env-changed=VITE_DESK_SERVER_URL");
    tauri_build::build()
}
