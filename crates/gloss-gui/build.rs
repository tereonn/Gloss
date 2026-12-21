//! Puts the page and the settings of the window into the program.
//!
//! The page is built apart, by `npm run build` in `web/`: cargo does not run Node. The build
//! stops here when `web/dist/` is missing or older than `web/src/`, and says what to run.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=web/src");
    println!("cargo:rerun-if-changed=web/dist/.built");

    if let Err(why) = page_is_built(Path::new("web")) {
        panic!("{why}: run `npm run build` in crates/gloss-gui/web");
    }
    tauri_build::build();
}

/// Returns whether the page in `web` is built from its sources as they are now.
fn page_is_built(web: &Path) -> Result<(), String> {
    let built = modified(&web.join("dist/.built")).map_err(|_| "the page is not built")?;
    let sources = fs::read_dir(web.join("src")).map_err(|why| format!("web/src: {why}"))?;
    for source in sources {
        let path = source.map_err(|why| format!("web/src: {why}"))?.path();
        if modified(&path).map_err(|why| format!("{}: {why}", path.display()))? > built {
            return Err(format!("the page is older than {}", path.display()));
        }
    }

    Ok(())
}

/// Returns when `path` was last changed.
fn modified(path: &Path) -> std::io::Result<SystemTime> {
    fs::metadata(path)?.modified()
}
