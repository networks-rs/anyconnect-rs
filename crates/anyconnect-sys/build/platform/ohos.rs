use std::{env, fs, path::PathBuf, process::Command};

use crate::common::{
    BuildContext, Dependencies, Dependency, LIBXML2_ENV, ZLIB_ENV, dependency_override,
    require_file, target_tool_override,
};

use super::PlatformBuild;

pub struct Ohos;

impl PlatformBuild for Ohos {
    fn name(&self) -> &'static str {
        "ohos"
    }

    fn configure_bindgen(
        &self,
        context: &BuildContext,
        builder: bindgen::Builder,
    ) -> bindgen::Builder {
        let sdk = sdk_native();
        builder
            .clang_arg(format!("--target={}", llvm_target(&context.target)))
            .clang_arg(format!("--sysroot={}", sdk.join("sysroot").display()))
    }

    fn discover_libxml2(&self, context: &BuildContext) -> Dependency {
        let force_vendored = env::var_os("CARGO_FEATURE_VENDORED_LIBXML2").is_some();
        if !force_vendored {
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
        }

        crate::vendor::libxml2::build_ohos(
            context,
            &native_compiler(context),
            &self.native_archiver(context),
        )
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
        let sysroot = sdk_native().join("sysroot");
        let include = sysroot.join("usr/include");
        require_file(&include.join("zlib.h"), "OpenHarmony SDK zlib header");
        Dependency {
            include_dirs: vec![include],
            lib_dirs: vec![sysroot.join("usr/lib").join(llvm_target(&context.target))],
            libs: vec!["z".to_owned()],
        }
    }

    fn configure_native_shims(
        &self,
        context: &BuildContext,
        _dependencies: &Dependencies,
        build: &mut cc::Build,
    ) {
        if target_tool_override("CC", &context.target).is_none() {
            build.compiler(native_compiler(context));
        }
    }

    fn configure_compiler(&self, context: &BuildContext, build: &mut cc::Build) {
        if target_tool_override("CC", &context.target).is_none() {
            build.compiler(native_compiler(context));
        }
    }

    fn native_archiver(&self, context: &BuildContext) -> PathBuf {
        target_tool_override("AR", &context.target)
            .unwrap_or_else(|| sdk_native().join("llvm/bin/llvm-ar"))
    }

    fn native_ranlib(&self, context: &BuildContext) -> PathBuf {
        target_tool_override("RANLIB", &context.target)
            .unwrap_or_else(|| sdk_native().join("llvm/bin/llvm-ranlib"))
    }

    fn emit_platform_links(&self, context: &BuildContext) {
        if !context.target.starts_with("armv7-") {
            return;
        }
        let compiler = native_compiler(context);
        let output = Command::new(&compiler)
            .arg("-print-libgcc-file-name")
            .output()
            .unwrap_or_else(|error| {
                panic!(
                    "failed to query OpenHarmony compiler {}: {error}",
                    compiler.display()
                )
            });
        assert!(
            output.status.success(),
            "OpenHarmony compiler {} could not locate its compiler runtime",
            compiler.display()
        );
        let builtins = PathBuf::from(
            String::from_utf8(output.stdout)
                .expect("OpenHarmony compiler returned a non-UTF-8 runtime path")
                .trim(),
        );
        require_file(&builtins, "OpenHarmony compiler builtins archive");

        let lib_dir = context.out.join("ohos-runtime");
        fs::create_dir_all(&lib_dir).expect("failed to create OpenHarmony runtime directory");
        let atomic = lib_dir.join("libatomic.a");
        fs::copy(&builtins, &atomic).unwrap_or_else(|error| {
            panic!(
                "failed to expose {} as {}: {error}",
                builtins.display(),
                atomic.display()
            )
        });
        println!("cargo:rustc-link-search=native={}", lib_dir.display());
    }
}

fn native_compiler(context: &BuildContext) -> PathBuf {
    target_tool_override("CC", &context.target).unwrap_or_else(|| {
        sdk_native()
            .join("llvm/bin")
            .join(format!("{}-clang", context.target))
    })
}

fn sdk_native() -> PathBuf {
    let (candidate, source) = if let Some(path) = env::var_os("OHOS_SDK_NATIVE") {
        (PathBuf::from(path), "OHOS_SDK_NATIVE")
    } else if let Some(path) = env::var_os("OHOS_NDK_HOME") {
        let root = PathBuf::from(path);
        let native = root.join("native");
        (
            if native.join("sysroot").is_dir() {
                native
            } else {
                root
            },
            "OHOS_NDK_HOME",
        )
    } else {
        panic!("OpenHarmony Native SDK is not configured; set OHOS_SDK_NATIVE or OHOS_NDK_HOME");
    };
    assert!(
        candidate.join("sysroot").is_dir()
            && candidate.join("llvm/bin/clang").is_file()
            && candidate.join("build/cmake/ohos.toolchain.cmake").is_file(),
        "{source}={} is not a complete OpenHarmony Native SDK root",
        candidate.display()
    );
    candidate
}

fn llvm_target(target: &str) -> &'static str {
    match target {
        "aarch64-unknown-linux-ohos" => "aarch64-linux-ohos",
        "armv7-unknown-linux-ohos" => "arm-linux-ohos",
        "x86_64-unknown-linux-ohos" => "x86_64-linux-ohos",
        _ => panic!("unsupported OpenHarmony target `{target}`"),
    }
}
