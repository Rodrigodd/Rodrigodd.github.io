//! Compiles the vendored tree-sitter grammars in `grammars/`, for the languages
//! arborium doesn't ship. See `src/highlight/linkerscript.rs`.

fn main() {
    let dir = std::path::Path::new("grammars/linkerscript");
    println!("cargo:rerun-if-changed={}", dir.join("parser.c").display());
    cc::Build::new()
        .include(dir)
        .opt_level_str("z")
        .warnings(false)
        .file(dir.join("parser.c"))
        .compile("tree_sitter_linkerscript");
}
