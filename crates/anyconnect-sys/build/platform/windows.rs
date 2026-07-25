use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::common::{
    BuildContext, Dependencies, Dependency, LIBXML2_ENV, LinkMode, ZLIB_ENV, dependency_override,
    native_compiler,
};

use super::PlatformBuild;

pub struct Windows;

impl PlatformBuild for Windows {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn configure_bindgen(
        &self,
        context: &BuildContext,
        mut builder: bindgen::Builder,
    ) -> bindgen::Builder {
        builder = builder.clang_arg(format!("--target={}", clang_target(&context.target)));
        for include in compiler_include_dirs(context, self) {
            builder = builder
                .clang_arg("-isystem")
                .clang_arg(include.display().to_string());
        }
        builder
    }

    fn discover_libxml2(&self, context: &BuildContext) -> Dependency {
        if let Some(dependency) = dependency_override(
            LIBXML2_ENV,
            "ANYCONNECT_LIBXML2_LIBS",
            Some("libxml2"),
            &["xml2"],
            "libxml/parser.h",
            "libxml2 public header",
        ) {
            return dependency;
        }
        if context.is_native() {
            if let Some(dependency) = Dependency::from_pkg_config("libxml-2.0") {
                if dependency
                    .include_dirs
                    .iter()
                    .any(|include| include.join("libxml/parser.h").is_file())
                {
                    return dependency;
                }
            }
        }
        panic!(
            "could not find libxml2 for `{}`; set {LIBXML2_ENV} to the Windows prefix",
            context.target
        );
    }

    fn discover_zlib(&self, context: &BuildContext) -> Dependency {
        if let Some(dependency) = dependency_override(
            ZLIB_ENV,
            "ANYCONNECT_ZLIB_LIBS",
            None,
            &["z"],
            "zlib.h",
            "zlib public header",
        ) {
            return dependency;
        }
        if context.is_native() {
            if let Some(dependency) = Dependency::from_pkg_config("zlib") {
                return dependency;
            }
        }
        panic!(
            "could not find zlib for `{}`; set {ZLIB_ENV} to the Windows prefix",
            context.target
        );
    }

    fn extend_compiler_flags(
        &self,
        _context: &BuildContext,
        _dependencies: &Dependencies,
        flags: &mut Vec<String>,
    ) {
        flags.push("-DLIBXML_STATIC".to_owned());
    }

    fn adjust_configure_libraries(
        &self,
        _context: &BuildContext,
        _mode: LinkMode,
        _native_shims: &Path,
        openssl_libs: &mut OsString,
        libxml2_libs: &mut OsString,
    ) {
        // Static MinGW OpenSSL uses the Windows certificate store and graphics
        // RNG APIs. libxml2's entropy implementation calls BCryptGenRandom.
        openssl_libs.push(" -lcrypt32 -lgdi32");
        libxml2_libs.push(" -lbcrypt");
    }

    fn autoconf_host(&self, context: &BuildContext) -> String {
        match context.target.as_str() {
            "x86_64-pc-windows-gnu" => "x86_64-w64-mingw32".to_owned(),
            "i686-pc-windows-gnu" => "i686-w64-mingw32".to_owned(),
            "aarch64-pc-windows-gnullvm" => "aarch64-w64-mingw32".to_owned(),
            _ => context.target.clone(),
        }
    }

    fn post_configure(&self, _context: &BuildContext, mode: LinkMode, build: &Path) {
        if mode != LinkMode::Dynamic {
            return;
        }
        let libtool = build.join("libtool");
        let contents =
            fs::read_to_string(&libtool).expect("failed to read generated libtool script");
        let file_magic = "deplibs_check_method=\"file_magic ^x86 archive import|^x86 DLL\"";
        if contents.contains("deplibs_check_method=\"pass_all\"") {
            return;
        }
        assert!(
            contents.contains(file_magic),
            "generated MinGW libtool script has an unexpected dependency check"
        );
        fs::write(
            &libtool,
            contents.replace(file_magic, "deplibs_check_method=\"pass_all\""),
        )
        .expect("failed to enable static dependencies in generated MinGW libtool script");
    }

    fn make_requires_no_undefined(&self, mode: LinkMode) -> bool {
        mode == LinkMode::Dynamic
    }

    fn dynamic_library_exists(&self, directory: &Path) -> bool {
        find_import_library(directory).is_some()
    }

    fn normalize_link_dir(
        &self,
        context: &BuildContext,
        directory: &Path,
        mode: LinkMode,
    ) -> PathBuf {
        if mode != LinkMode::Dynamic {
            return directory.to_owned();
        }
        let import = find_import_library(directory)
            .expect("MinGW import library disappeared after validation");
        let link_dir = context.out.join("windows-import");
        fs::create_dir_all(&link_dir).expect("failed to create Windows import library directory");
        fs::copy(&import, link_dir.join("libopenconnect.a"))
            .expect("failed to normalize the MinGW import library name");
        link_dir
    }

    fn dependency_link_kind(&self) -> &'static str {
        "static"
    }

    fn emit_platform_links(&self, _context: &BuildContext) {
        for library in [
            "ws2_32", "secur32", "crypt32", "bcrypt", "iphlpapi", "shlwapi",
        ] {
            println!("cargo:rustc-link-lib=dylib={library}");
        }
    }
}

fn clang_target(target: &str) -> &str {
    match target {
        "x86_64-pc-windows-gnu" => "x86_64-w64-windows-gnu",
        "i686-pc-windows-gnu" => "i686-w64-windows-gnu",
        "aarch64-pc-windows-gnullvm" => "aarch64-w64-windows-gnu",
        _ => target,
    }
}

fn compiler_include_dirs(context: &BuildContext, platform: &dyn PlatformBuild) -> Vec<PathBuf> {
    let compiler = native_compiler(context, platform);
    let input = context.out.join("bindgen-empty.c");
    fs::write(&input, "").expect("failed to create bindgen compiler probe");
    let output = compiler
        .to_command()
        .args(["-E", "-v", "-x", "c"])
        .arg(&input)
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "failed to query target compiler {}: {error}",
                compiler.path().display()
            )
        });
    assert!(
        output.status.success(),
        "target compiler {} could not report its header search path:\n{}",
        compiler.path().display(),
        String::from_utf8_lossy(&output.stderr)
    );

    let mut in_search_list = false;
    let mut include_dirs = Vec::new();
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        if line.contains("#include <...> search starts here:") {
            in_search_list = true;
            continue;
        }
        if in_search_list && line.contains("End of search list.") {
            break;
        }
        if in_search_list {
            let path = line
                .trim()
                .strip_suffix(" (framework directory)")
                .unwrap_or(line.trim());
            let path = PathBuf::from(path);
            if path.is_dir() {
                include_dirs.push(path);
            }
        }
    }
    assert!(
        !include_dirs.is_empty(),
        "target compiler {} did not report any header search paths",
        compiler.path().display()
    );
    include_dirs
}

fn find_import_library(directory: &Path) -> Option<PathBuf> {
    directory
        .read_dir()
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".dll.a"))
        })
}
