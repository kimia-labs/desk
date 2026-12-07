fn main() {
    // Baked in via option_env! in lib.rs; rebuild when it changes.
    println!("cargo:rerun-if-env-changed=HELIUS_RPC_URL");
    tauri_build::build()
}
