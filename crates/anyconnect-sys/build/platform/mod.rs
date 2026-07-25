mod android;
mod apple;
mod ohos;
mod unix;
mod windows;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::common::{BuildContext, Dependencies, Dependency, LinkMode, target_tool_override};

pub trait PlatformBuild {
    fn name(&self) -> &'static str;

    fn configure_bindgen(
        &self,
        _context: &BuildContext,
        builder: bindgen::Builder,
    ) -> bindgen::Builder {
        builder
    }

    fn discover_libxml2(&self, context: &BuildContext) -> Dependency;

    fn discover_zlib(&self, context: &BuildContext) -> Dependency;

    fn configure_native_shims(
        &self,
        _context: &BuildContext,
        _dependencies: &Dependencies,
        _build: &mut cc::Build,
    ) {
    }

    fn configure_compiler(&self, _context: &BuildContext, _build: &mut cc::Build) {}

    fn native_archiver(&self, context: &BuildContext) -> PathBuf {
        target_tool_override("AR", &context.target).unwrap_or_else(|| PathBuf::from("ar"))
    }

    fn native_ranlib(&self, context: &BuildContext) -> PathBuf {
        target_tool_override("RANLIB", &context.target).unwrap_or_else(|| PathBuf::from("ranlib"))
    }

    fn extend_compiler_flags(
        &self,
        _context: &BuildContext,
        _dependencies: &Dependencies,
        _flags: &mut Vec<String>,
    ) {
    }

    fn adjust_configure_libraries(
        &self,
        _context: &BuildContext,
        _mode: LinkMode,
        _native_shims: &Path,
        _openssl_libs: &mut OsString,
        _libxml2_libs: &mut OsString,
    ) {
    }

    fn autoconf_host(&self, context: &BuildContext) -> String {
        context.target.clone()
    }

    fn post_configure(&self, _context: &BuildContext, _mode: LinkMode, _build: &Path) {}

    fn make_requires_no_undefined(&self, _mode: LinkMode) -> bool {
        false
    }

    fn dynamic_library_exists(&self, directory: &Path) -> bool {
        directory.join("libopenconnect.so").is_file()
    }

    fn normalize_link_dir(
        &self,
        _context: &BuildContext,
        directory: &Path,
        _mode: LinkMode,
    ) -> PathBuf {
        directory.to_owned()
    }

    fn dependency_link_kind(&self) -> &'static str {
        "dylib"
    }

    fn emit_extra_dependency_links(&self) {}

    fn emit_platform_links(&self, _context: &BuildContext) {}

    fn configuration_tag(&self, _context: &BuildContext) -> String {
        self.name().to_owned()
    }
}

pub fn select(context: &BuildContext) -> Box<dyn PlatformBuild> {
    if context.target_env == "ohos" {
        Box::new(ohos::Ohos)
    } else {
        match context.target_os.as_str() {
            "android" => Box::new(android::Android),
            "ios" | "macos" => Box::new(apple::Apple),
            "windows" => Box::new(windows::Windows),
            _ => Box::new(unix::Unix),
        }
    }
}
