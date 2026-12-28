//! Deflates yt-dlp's EJS solver scripts (`ejs/yt.solver.{lib,core}.min.js`) into `OUT_DIR`,
//! a third of their size in the exe. `js::ejs_script` inflates them for the
//! rare run that preprocesses a new player.
#![allow(
    clippy::print_stdout,
    reason = "cargo reads a build script's instructions from its stdout"
)]

use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::DeflateEncoder;

fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    for name in ["yt.solver.lib.min.js", "yt.solver.core.min.js"] {
        let path = format!("ejs/{name}");
        println!("cargo:rerun-if-changed={path}");
        let js = std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::best());
        deflate.write_all(&js).expect("deflate the EJS script");
        std::fs::write(
            Path::new(&out).join(format!("{name}.deflate")),
            deflate.finish().expect("deflate the EJS script"),
        )
        .expect("write the deflated EJS script");
    }
}
