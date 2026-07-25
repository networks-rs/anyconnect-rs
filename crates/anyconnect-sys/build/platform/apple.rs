use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

use crate::common::{
    BuildContext, Dependencies, Dependency, LIBXML2_ENV, ZLIB_ENV, dependency_override,
    require_file,
};

use super::PlatformBuild;

pub struct Apple;

impl PlatformBuild for Apple {
    fn name(&self) -> &'static str {
        "apple"
    }

    fn configure_bindgen(
        &self,
        context: &BuildContext,
        builder: bindgen::Builder,
    ) -> bindgen::Builder {
        let sdk = sdk_path(context);
        builder
            .clang_arg(format!("--target={}", clang_target(context)))
            .clang_arg("-isysroot")
            .clang_arg(sdk.display().to_string())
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
                // Homebrew's SDK shim may omit the libxml2 include directory.
                if dependency
                    .include_dirs
                    .iter()
                    .any(|include| include.join("libxml/parser.h").is_file())
                {
                    return dependency;
                }
            }
        }
        let sdk = sdk_path(context);
        let include = sdk.join("usr/include/libxml2");
        require_file(&include.join("libxml/parser.h"), "Apple SDK libxml2 header");
        Dependency {
            include_dirs: vec![include],
            lib_dirs: vec![sdk.join("usr/lib")],
            libs: vec!["xml2".to_owned()],
        }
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
        let sdk = sdk_path(context);
        Dependency {
            include_dirs: vec![sdk.join("usr/include")],
            lib_dirs: vec![sdk.join("usr/lib")],
            libs: vec!["z".to_owned()],
        }
    }

    fn extend_compiler_flags(
        &self,
        context: &BuildContext,
        _dependencies: &Dependencies,
        flags: &mut Vec<String>,
    ) {
        flags.extend(["-arch".to_owned(), architecture(&context.target).to_owned()]);
    }

    fn autoconf_host(&self, context: &BuildContext) -> String {
        match context.target.as_str() {
            "aarch64-apple-ios" | "aarch64-apple-ios-sim" => "aarch64-apple-darwin".to_owned(),
            "x86_64-apple-ios" => "x86_64-apple-darwin".to_owned(),
            _ => context.target.clone(),
        }
    }

    fn dynamic_library_exists(&self, directory: &Path) -> bool {
        directory.join("libopenconnect.dylib").is_file()
    }

    fn emit_extra_dependency_links(&self) {
        println!("cargo:rustc-link-lib=dylib=iconv");
    }

    fn configuration_tag(&self, context: &BuildContext) -> String {
        format!("apple:{}", architecture(&context.target))
    }
}

fn sdk_path(context: &BuildContext) -> PathBuf {
    if let Some(path) = env::var_os("SDKROOT").map(PathBuf::from) {
        if path.is_dir() {
            return path;
        }
    }
    let sdk = match (context.target_os.as_str(), context.target.as_str()) {
        ("ios", "x86_64-apple-ios" | "aarch64-apple-ios-sim") => "iphonesimulator",
        ("ios", _) => "iphoneos",
        _ => "macosx",
    };
    let output = Command::new("xcrun")
        .args(["--sdk", sdk, "--show-sdk-path"])
        .output()
        .unwrap_or_else(|error| panic!("failed to execute xcrun: {error}"));
    assert!(
        output.status.success(),
        "xcrun could not locate the {sdk} SDK"
    );
    PathBuf::from(
        String::from_utf8(output.stdout)
            .expect("xcrun returned a non-UTF-8 SDK path")
            .trim(),
    )
}

fn clang_target(context: &BuildContext) -> String {
    let macos = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "12.0".to_owned());
    let ios = env::var("IPHONEOS_DEPLOYMENT_TARGET").unwrap_or_else(|_| "13.0".to_owned());
    match context.target.as_str() {
        "aarch64-apple-darwin" => format!("arm64-apple-macosx{macos}"),
        "x86_64-apple-darwin" => format!("x86_64-apple-macosx{macos}"),
        "aarch64-apple-ios" => format!("arm64-apple-ios{ios}"),
        "aarch64-apple-ios-sim" => format!("arm64-apple-ios{ios}-simulator"),
        "x86_64-apple-ios" => format!("x86_64-apple-ios{ios}-simulator"),
        target => panic!("unsupported Apple Rust target: {target}"),
    }
}

fn architecture(target: &str) -> &'static str {
    if target.starts_with("aarch64-") {
        "arm64"
    } else if target.starts_with("x86_64-") {
        "x86_64"
    } else {
        panic!("unsupported Apple Rust target: {target}");
    }
}
