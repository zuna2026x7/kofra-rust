mod auth;
mod catalogue;
mod files;
mod misc;
mod routes;
mod server;
mod store;
mod theme;
mod util;

use std::sync::Arc;

fn main() {
    util::tune_allocator();
    let cfg = server::Config::from_env();
    let app = match server::App::new(cfg) {
        Ok(app) => Arc::new(app),
        Err(e) => {
            eprintln!("kofra-rust: {e}");
            std::process::exit(1);
        }
    };
    if app.setup_required() {
        eprintln!(
            "kofra-rust: first start — finish setup at http://localhost:{}/setup?token={} (also in setup-link.txt in the data folder)",
            app.cfg.port, app.setup_token
        );
    }
    if let Err(e) = server::serve(app) {
        eprintln!("kofra-rust: {e}");
        std::process::exit(1);
    }
}
