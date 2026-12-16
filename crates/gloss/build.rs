//! Builds the set of grammars gloss colours code with: those of `bat` and the ones in `grammars/`,
//! which stand in for what is missing there. Adding one takes a third of a second, too long for
//! every start of gloss; the set built here is read in a few milliseconds.

use std::env;
use std::error::Error;
use std::path::Path;

use syntect::dumps;

/// Writes the set into the directory cargo gives for what is made during a build.
///
/// # Errors
/// - a grammar in `grammars/` is not readable or is written wrong;
/// - the set is not written.
fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=grammars");

    let mut grammars = two_face::syntax::extra_newlines().into_builder();
    grammars.add_from_folder("grammars", true)?;
    let built = Path::new(&env::var("OUT_DIR")?).join("grammars.bin");
    dumps::dump_to_uncompressed_file(&grammars.build(), built)?;

    Ok(())
}
