use std::path::{Path, PathBuf};

use crate::common::{BuildContext, Dependency, LIBXML2_ENV, ZLIB_ENV, dependency_override};

use super::PlatformBuild;

pub struct Unix;

impl PlatformBuild for Unix {
    fn name(&self) -> &'static str {
        "unix"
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
            "could not find libxml2 for `{}`; install its development package or set \
             {LIBXML2_ENV} to the target prefix",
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
            if Path::new("/usr/include/zlib.h").is_file() {
                return Dependency {
                    include_dirs: vec![PathBuf::from("/usr/include")],
                    lib_dirs: Vec::new(),
                    libs: vec!["z".to_owned()],
                };
            }
        }
        panic!(
            "could not find zlib for `{}`; install its development package or set \
             {ZLIB_ENV} to the target prefix",
            context.target
        );
    }
}
