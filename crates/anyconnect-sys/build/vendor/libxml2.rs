use std::{fs, path::Path};

use crate::common::{BuildContext, Dependency, require_file};

const VERSION: &str = "2.15.3";
const SOURCES: &[&str] = &[
    "buf.c",
    "chvalid.c",
    "dict.c",
    "encoding.c",
    "entities.c",
    "error.c",
    "globals.c",
    "hash.c",
    "list.c",
    "parser.c",
    "parserInternals.c",
    "SAX2.c",
    "threads.c",
    "tree.c",
    "uri.c",
    "valid.c",
    "xmlIO.c",
    "xmlmemory.c",
    "xmlstring.c",
    "HTMLparser.c",
    "HTMLtree.c",
    "xmlsave.c",
];

pub fn build_ohos(context: &BuildContext, compiler: &Path, archiver: &Path) -> Dependency {
    let source = context.manifest.join("vendor/libxml2");
    let include = source.join("include");
    let config = source.join("config/ohos");
    let version = fs::read_to_string(source.join("VERSION"))
        .expect("failed to read vendored libxml2 version");
    assert_eq!(
        version.trim(),
        VERSION,
        "vendored libxml2 version does not match the build integration"
    );
    require_file(
        &include.join("libxml/parser.h"),
        "vendored libxml2 public header",
    );
    require_file(&config.join("config.h"), "vendored libxml2 OHOS config");

    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:warning=compiling vendored libxml2 {VERSION} for {}",
        context.target
    );

    let output = context.out.join("vendored-libxml2");
    fs::create_dir_all(&output).expect("failed to create vendored libxml2 output directory");
    let mut build = cc::Build::new();
    build
        .target(&context.target)
        .host(&context.host)
        .compiler(compiler)
        .archiver(archiver)
        .out_dir(&output)
        .include(&config)
        .include(&source)
        .include(&include)
        .define("LIBXML_STATIC", None)
        .files(SOURCES.iter().map(|file| source.join(file)))
        .flag_if_supported("-std=c11")
        .pic(true)
        .opt_level(2)
        .warnings(false)
        .cargo_metadata(false)
        .compile("xml2");

    let library = output.join("libxml2.a");
    require_file(&library, "vendored libxml2 static library");
    Dependency {
        include_dirs: vec![include],
        lib_dirs: vec![output],
        libs: vec!["xml2".to_owned()],
    }
}

#[cfg(test)]
mod tests {
    use super::SOURCES;

    #[test]
    fn source_list_has_no_duplicates() {
        let mut sources = SOURCES.to_vec();
        sources.sort_unstable();
        sources.dedup();
        assert_eq!(sources.len(), SOURCES.len());
    }
}
