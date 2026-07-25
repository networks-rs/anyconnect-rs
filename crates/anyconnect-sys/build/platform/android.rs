use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::common::{
    BuildContext, Dependencies, Dependency, LIBXML2_ENV, LinkMode, ZLIB_ENV, dependency_override,
    require_file, shell_escape,
};

use super::PlatformBuild;

pub struct Android;

impl PlatformBuild for Android {
    fn name(&self) -> &'static str {
        "android"
    }

    fn configure_bindgen(
        &self,
        context: &BuildContext,
        builder: bindgen::Builder,
    ) -> bindgen::Builder {
        let sysroot = ndk_prebuilt().join("sysroot");
        builder
            .clang_arg(format!("--target={}", clang_target(context)))
            .clang_arg(format!("--sysroot={}", sysroot.display()))
    }

    fn discover_libxml2(&self, context: &BuildContext) -> Dependency {
        dependency_override(
            LIBXML2_ENV,
            "ANYCONNECT_LIBXML2_LIBS",
            Some("libxml2"),
            &["xml2"],
            "libxml/parser.h",
            "libxml2 public header",
        )
        .unwrap_or_else(|| {
            panic!(
                "could not find libxml2 for `{}`; set {LIBXML2_ENV} to the Android prefix",
                context.target
            )
        })
    }

    fn discover_zlib(&self, _context: &BuildContext) -> Dependency {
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
        let sysroot = ndk_prebuilt().join("sysroot");
        let include = sysroot.join("usr/include");
        require_file(&include.join("zlib.h"), "Android NDK zlib header");
        Dependency {
            include_dirs: vec![include],
            // Let Clang select the API-specific libz.so stub. Adding the
            // architecture directory could accidentally select libz.a.
            lib_dirs: Vec::new(),
            libs: vec!["z".to_owned()],
        }
    }

    fn configure_native_shims(
        &self,
        context: &BuildContext,
        dependencies: &Dependencies,
        build: &mut cc::Build,
    ) {
        let stdio = context.manifest.join("src/android_openssl_stdio.c");
        let header = context.manifest.join("src/android_openssl_stdio.h");
        println!("cargo:rerun-if-changed={}", stdio.display());
        println!("cargo:rerun-if-changed={}", header.display());
        build
            .file(stdio)
            .includes(&dependencies.openssl.include_dirs);
    }

    fn extend_compiler_flags(
        &self,
        context: &BuildContext,
        dependencies: &Dependencies,
        flags: &mut Vec<String>,
    ) {
        let compat = context.manifest.join("src/android_openssl_stdio.h");
        flags.push("-D_GNU_SOURCE".to_owned());
        flags.extend(
            dependencies
                .openssl
                .include_dirs
                .iter()
                .map(|include| format!("-I{}", shell_escape(include.as_os_str()))),
        );
        flags.extend(["-include".to_owned(), shell_escape(compat.as_os_str())]);
    }

    fn adjust_configure_libraries(
        &self,
        _context: &BuildContext,
        mode: LinkMode,
        native_shims: &Path,
        openssl_libs: &mut OsString,
        _libxml2_libs: &mut OsString,
    ) {
        if mode == LinkMode::Dynamic {
            let mut combined = OsString::from(shell_escape(native_shims.as_os_str()));
            combined.push(" ");
            combined.push(&*openssl_libs);
            *openssl_libs = combined;
        }
    }

    fn make_requires_no_undefined(&self, mode: LinkMode) -> bool {
        mode == LinkMode::Dynamic
    }

    fn configuration_tag(&self, _context: &BuildContext) -> String {
        format!(
            "android:{}",
            env::var("ANDROID_API_LEVEL").unwrap_or_else(|_| "23".to_owned())
        )
    }
}

fn ndk_prebuilt() -> PathBuf {
    let ndk = ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"]
        .into_iter()
        .find_map(env::var_os)
        .map_or_else(
            || {
                panic!(
                    "Android NDK is not configured; set ANDROID_NDK_HOME, \
                     ANDROID_NDK_ROOT, or NDK_HOME"
                )
            },
            PathBuf::from,
        );
    let toolchains = ndk.join("toolchains/llvm/prebuilt");
    fs::read_dir(&toolchains)
        .unwrap_or_else(|error| {
            panic!(
                "failed to inspect Android NDK toolchains at {}: {error}",
                toolchains.display()
            )
        })
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.join("sysroot/usr/include/zlib.h").is_file())
        .unwrap_or_else(|| {
            panic!(
                "{} does not contain a complete LLVM NDK prebuilt",
                ndk.display()
            )
        })
}

fn clang_target(context: &BuildContext) -> String {
    let llvm = match context.target.as_str() {
        "aarch64-linux-android" => "aarch64-linux-android",
        "armv7-linux-androideabi" => "armv7a-linux-androideabi",
        "i686-linux-android" => "i686-linux-android",
        "x86_64-linux-android" => "x86_64-linux-android",
        target => panic!("unsupported Android Rust target: {target}"),
    };
    let api = env::var("ANDROID_API_LEVEL").unwrap_or_else(|_| "23".to_owned());
    format!("{llvm}{api}")
}
