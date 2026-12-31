//! Dev-only: serve git/fs commands over HTTP for browser-based UI testing (see src/devbridge.rs).
fn main() -> std::io::Result<()> {
    // ssh asking for a saved session's password (this binary is SSH_ASKPASS here, like the app).
    if let Some(code) = devcat_lib::askpass_main() {
        std::process::exit(code);
    }
    let port = std::env::var("DEVBRIDGE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(1430);
    // (one big match answers every command: a debug build's frame of it doesn't fit 2 MB)
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(16 * 1024 * 1024).build()?;
    rt.block_on(devcat_lib::devbridge::serve(port))
}
