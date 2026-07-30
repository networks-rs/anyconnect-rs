use std::{
    collections::BTreeSet,
    env,
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::platform::PlatformBuild;

const SOURCE_ENV: &str = "ANYCONNECT_SOURCE_DIR";
const LIB_ENV: &str = "ANYCONNECT_LIB_DIR";
const NO_LINK_ENV: &str = "ANYCONNECT_SYS_NO_LINK";
pub const LIBXML2_ENV: &str = "ANYCONNECT_LIBXML2_DIR";
pub const ZLIB_ENV: &str = "ANYCONNECT_ZLIB_DIR";
const OPENSSL_ENV: &str = "ANYCONNECT_OPENSSL_DIR";
const OPENCONNECT_VERSION: &str = "9.20";
const OPENCONNECT_COMMIT: &str = "8ae87c089bac597d9e09902bbedd03e0c45d8269";
const OPENCONNECT_RELEASE_OVERLAY: &str = "build-aux/openconnect-9.20";
const REDIECT_TUN_DNS_FEATURE_ENV: &str = "CARGO_FEATURE_REDIECT_TUN_DNS";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkMode {
    Static,
    Dynamic,
}

impl LinkMode {
    fn detect() -> Self {
        if env::var_os("CARGO_FEATURE_STATIC").is_some() {
            Self::Static
        } else {
            Self::Dynamic
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Dynamic => "dynamic",
        }
    }

    const fn cargo_kind(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Dynamic => "dylib",
        }
    }
}

#[derive(Debug)]
pub struct Dependency {
    pub include_dirs: Vec<PathBuf>,
    pub lib_dirs: Vec<PathBuf>,
    pub libs: Vec<String>,
}

impl Dependency {
    pub fn from_prefix(prefix: &Path, header_subdir: Option<&str>, libs: &[&str]) -> Self {
        let include = prefix.join("include");
        let include = header_subdir.map_or(include.clone(), |subdir| {
            let nested = include.join(subdir);
            if nested.is_dir() { nested } else { include }
        });
        let lib_dirs = [prefix.join("lib"), prefix.join("lib64")]
            .into_iter()
            .filter(|path| path.is_dir())
            .collect();
        Self {
            include_dirs: vec![include],
            lib_dirs,
            libs: libs.iter().map(ToString::to_string).collect(),
        }
    }

    pub fn from_pkg_config(name: &str) -> Option<Self> {
        let library = pkg_config::Config::new()
            .cargo_metadata(false)
            .print_system_libs(false)
            .probe(name)
            .ok()?;
        Some(Self {
            include_dirs: library.include_paths,
            lib_dirs: library.link_paths,
            libs: library.libs,
        })
    }

    fn cflags(&self) -> OsString {
        joined_flags(
            self.include_dirs
                .iter()
                .map(|path| ("-I", path.as_os_str())),
        )
    }

    fn ldflags(&self) -> OsString {
        let directories = self.lib_dirs.iter().map(|path| ("-L", path.as_os_str()));
        let libraries = self.libs.iter().map(|library| ("-l", OsStr::new(library)));
        joined_flags(directories.chain(libraries))
    }
}

pub struct BuildContext {
    pub manifest: PathBuf,
    pub source: PathBuf,
    pub out: PathBuf,
    pub target: String,
    pub host: String,
    pub target_os: String,
    pub target_env: String,
}

impl BuildContext {
    pub fn from_env() -> Self {
        let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let source = configured_source(&manifest);
        Self {
            manifest,
            source,
            out: PathBuf::from(env::var_os("OUT_DIR").unwrap()),
            target: env::var("TARGET").expect("Cargo did not set TARGET"),
            host: env::var("HOST").expect("Cargo did not set HOST"),
            target_os: env::var("CARGO_CFG_TARGET_OS").expect("Cargo did not set target OS"),
            target_env: env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default(),
        }
    }

    pub fn is_native(&self) -> bool {
        self.target == self.host
    }
}

pub fn build(context: &BuildContext, platform: &dyn PlatformBuild) {
    emit_rerun_rules();

    if env::var_os(SOURCE_ENV).is_none() {
        verify_vendored_source(&context.source);
    }
    println!("cargo:rerun-if-changed={}", context.source.display());
    require_file(
        &context.source.join("openconnect.h"),
        "OpenConnect public header",
    );
    generate_bindings(context, platform);

    if env::var_os(NO_LINK_ENV).is_some() || env::var_os("DOCS_RS").is_some() {
        println!("cargo:warning=generated OpenConnect bindings without linking the native library");
        return;
    }

    let mode = LinkMode::detect();
    let dependencies = Dependencies::discover(context, platform);
    let native_shims = build_native_shims(context, platform, &dependencies);

    let lib_dir = env::var_os(LIB_ENV).map_or_else(
        || build_from_source(context, platform, mode, &dependencies, &native_shims),
        PathBuf::from,
    );
    require_native_library(&lib_dir, platform, mode);
    let link_dir = platform.normalize_link_dir(context, &lib_dir, mode);

    println!("cargo:rustc-link-search=native={}", link_dir.display());
    println!("cargo:rustc-link-lib={}=openconnect", mode.cargo_kind());
    dependencies.emit_links(platform);
    platform.emit_platform_links(context);
    println!("cargo:rustc-link-search=native={}", context.out.display());
    println!("cargo:rustc-link-lib=static=anyconnect_native_shims");

    println!("cargo:root={}", context.source.display());
    println!("cargo:include={}", context.source.display());
    println!("cargo:libdir={}", lib_dir.display());
    println!("cargo:linkage={}", mode.as_str());
}

/// No-op progress logger required because `OpenConnect` never NULL-checks progress.
fn build_native_shims(
    context: &BuildContext,
    platform: &dyn PlatformBuild,
    dependencies: &Dependencies,
) -> PathBuf {
    println!("cargo:rerun-if-changed=src/progress_stub.c");
    let mut build = cc::Build::new();
    build
        .file(context.manifest.join("src/progress_stub.c"))
        .warnings(false)
        .cargo_metadata(false)
        .target(&context.target)
        .host(&context.host)
        .opt_level(2);
    platform.configure_native_shims(context, dependencies, &mut build);
    build.compile("anyconnect_native_shims");
    context.out.join("libanyconnect_native_shims.a")
}

fn emit_rerun_rules() {
    println!("cargo:rerun-if-changed=src/wrapper.h");
    println!("cargo:rerun-if-changed=vendor/openconnect/openconnect.h");
    println!("cargo:rerun-if-changed=vendor/openconnect/configure.ac");
    println!("cargo:rerun-if-changed=vendor/openconnect/Makefile.am");
    println!("cargo:rerun-if-changed={OPENCONNECT_RELEASE_OVERLAY}");
    println!("cargo:rerun-if-changed=build");

    for variable in [
        SOURCE_ENV,
        LIB_ENV,
        NO_LINK_ENV,
        LIBXML2_ENV,
        ZLIB_ENV,
        OPENSSL_ENV,
        "ANYCONNECT_LIBXML2_LIBS",
        "CARGO_FEATURE_VENDORED_LIBXML2",
        "ANYCONNECT_ZLIB_LIBS",
        "DEP_OPENSSL_INCLUDE",
        "DEP_OPENSSL_ROOT",
        "CC",
        "CFLAGS",
        "AR",
        "RANLIB",
        "LD",
        "MAKE",
        "SDKROOT",
        "MACOSX_DEPLOYMENT_TARGET",
        "IPHONEOS_DEPLOYMENT_TARGET",
        "OHOS_SDK_NATIVE",
        "OHOS_NDK_HOME",
        "ANDROID_NDK_HOME",
        "ANDROID_NDK_ROOT",
        "NDK_HOME",
        "ANDROID_API_LEVEL",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
        if let Ok(target) = env::var("TARGET") {
            println!(
                "cargo:rerun-if-env-changed={}_{}",
                target.to_uppercase().replace('-', "_"),
                variable
            );
        }
    }
}

fn configured_source(manifest: &Path) -> PathBuf {
    env_os(SOURCE_ENV).map_or_else(|| manifest.join("vendor/openconnect"), PathBuf::from)
}

fn verify_vendored_source(source: &Path) {
    assert!(
        source.join("openconnect.h").is_file(),
        "OpenConnect source is missing; initialize the pinned submodule with \
         `git submodule update --init --recursive`"
    );
    let configure_ac = source.join("configure.ac");
    require_file(&configure_ac, "OpenConnect configure input");
    let contents = fs::read_to_string(&configure_ac)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", configure_ac.display()));
    assert!(
        contents.contains(&format!("AC_INIT([openconnect], [{OPENCONNECT_VERSION}])")),
        "vendor/openconnect is not OpenConnect {OPENCONNECT_VERSION}; initialize the pinned \
         submodule with `git submodule update --init --recursive`"
    );
}

fn prepare_distribution_source(manifest: &Path, source: &Path, out: &Path) -> PathBuf {
    if source.join("configure").is_file() {
        return source.to_owned();
    }

    let overlay = manifest.join(OPENCONNECT_RELEASE_OVERLAY);
    require_file(
        &overlay.join("configure"),
        "OpenConnect release configure script",
    );
    require_file(
        &overlay.join("config.h.in"),
        "OpenConnect release config template",
    );
    require_file(
        &overlay.join("version.c"),
        "OpenConnect release version source",
    );

    let staged = out.join("source");
    if staged.is_dir() {
        fs::remove_dir_all(&staged).expect("failed to reset staged OpenConnect source");
    }
    copy_source_tree(source, &staged);
    copy_source_tree(&overlay, &staged);
    staged
}

fn copy_source_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap_or_else(|error| {
        panic!(
            "failed to create staged source directory {}: {error}",
            destination.display()
        )
    });
    let entries = fs::read_dir(source)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", source.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| {
            panic!("failed to read an entry from {}: {error}", source.display())
        });
        if entry.file_name() == OsStr::new(".git") {
            continue;
        }
        let from = entry.path();
        let to = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .unwrap_or_else(|error| panic!("failed to inspect {}: {error}", from.display()));
        if file_type.is_dir() {
            copy_source_tree(&from, &to);
        } else if file_type.is_file() {
            fs::copy(&from, &to).unwrap_or_else(|error| {
                panic!(
                    "failed to stage {} as {}: {error}",
                    from.display(),
                    to.display()
                )
            });
        } else {
            panic!(
                "unsupported file type in OpenConnect source: {}",
                from.display()
            );
        }
    }
}

fn generate_bindings(context: &BuildContext, platform: &dyn PlatformBuild) {
    let header = context.source.join("openconnect.h");
    println!("cargo:rerun-if-changed={}", header.display());

    let builder = bindgen::Builder::default()
        .header(context.manifest.join("src/wrapper.h").display().to_string())
        .clang_arg(format!("-I{}", context.source.display()))
        .allowlist_function("anyconnect_rs_.*")
        .allowlist_function("openconnect_.*")
        .allowlist_type("openconnect_.*")
        .allowlist_type("oc_.*")
        .allowlist_var("OPENCONNECT_.*")
        .allowlist_var("OC_.*")
        .allowlist_var("PRG_.*")
        .allowlist_var("RECONNECT_.*")
        .derive_default(true)
        .generate_comments(true)
        .layout_tests(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));
    let bindings = platform
        .configure_bindgen(context, builder)
        .generate()
        .expect("failed to generate OpenConnect bindings with libclang");
    bindings
        .write_to_file(context.out.join("bindings.rs"))
        .expect("failed to write generated OpenConnect bindings");
}

pub struct Dependencies {
    pub openssl: Dependency,
    pub libxml2: Dependency,
    pub zlib: Dependency,
}

impl Dependencies {
    fn discover(context: &BuildContext, platform: &dyn PlatformBuild) -> Self {
        Self {
            openssl: discover_openssl(),
            libxml2: platform.discover_libxml2(context),
            zlib: platform.discover_zlib(context),
        }
    }

    fn emit_links(&self, platform: &dyn PlatformBuild) {
        let mut paths = BTreeSet::new();
        let mut libraries = BTreeSet::new();
        for dependency in [&self.libxml2, &self.zlib] {
            paths.extend(dependency.lib_dirs.iter());
            libraries.extend(dependency.libs.iter().map(String::as_str));
        }
        for path in paths {
            println!("cargo:rustc-link-search=native={}", path.display());
        }
        let kind = platform.dependency_link_kind();
        for library in libraries {
            println!("cargo:rustc-link-lib={kind}={library}");
        }
        platform.emit_extra_dependency_links();
    }
}

fn discover_openssl() -> Dependency {
    if let Some(prefix) = env_os(OPENSSL_ENV).map(PathBuf::from) {
        return Dependency::from_prefix(&prefix, None, &["ssl", "crypto"]);
    }

    let include = env::var_os("DEP_OPENSSL_INCLUDE").map_or_else(
        || panic!("Cargo did not provide DEP_OPENSSL_INCLUDE from openssl-sys"),
        PathBuf::from,
    );
    require_file(&include.join("openssl/ssl.h"), "OpenSSL public header");
    let root = env::var_os("DEP_OPENSSL_ROOT")
        .map(PathBuf::from)
        .or_else(|| include.parent().map(Path::to_path_buf));
    let lib_dirs = root
        .into_iter()
        .flat_map(|root| [root.join("lib"), root.join("lib64")])
        .filter(|path| path.is_dir())
        .collect();
    Dependency {
        include_dirs: vec![include],
        lib_dirs,
        libs: vec!["ssl".to_owned(), "crypto".to_owned()],
    }
}

pub fn dependency_override(
    prefix_variable: &str,
    libraries_variable: &str,
    header_subdir: Option<&str>,
    libraries: &[&str],
    header: &str,
    description: &str,
) -> Option<Dependency> {
    let prefix = env_os(prefix_variable).map(PathBuf::from)?;
    let mut dependency = Dependency::from_prefix(&prefix, header_subdir, libraries);
    override_libraries(libraries_variable, &mut dependency);
    require_file(&dependency.include_dirs[0].join(header), description);
    Some(dependency)
}

fn override_libraries(variable: &str, dependency: &mut Dependency) {
    if let Some(value) = env_os(variable) {
        dependency.libs = value
            .to_string_lossy()
            .split(':')
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }
}

fn build_from_source(
    context: &BuildContext,
    platform: &dyn PlatformBuild,
    mode: LinkMode,
    dependencies: &Dependencies,
    native_shims: &Path,
) -> PathBuf {
    let out = context.out.join("native");
    let source = prepare_distribution_source(&context.manifest, &context.source, &out);
    let build = out.join("build");
    let prefix = out.join("install");
    let config = build_configuration(context, platform, mode, dependencies);
    let stamp = out.join("build-configuration.txt");

    // The cross builds intentionally disable Automake dependency tracking.
    // Since the staged source tree is recreated whenever this build script
    // runs, an internal header change would otherwise leave ABI-incompatible
    // objects from the previous build beside newly compiled ones.
    if build.is_dir() {
        fs::remove_dir_all(&build).expect("failed to reset staged native build directory");
    }
    reset_native_build_if_changed(&build, &prefix, &stamp, &config);
    fs::create_dir_all(&build).expect("failed to create native build directory");
    let config_include = build.join("cargo-config");
    fs::create_dir_all(&config_include).expect("failed to create native config include directory");
    fs::create_dir_all(out.join("empty-pkgconfig"))
        .expect("failed to create isolated pkg-config directory");

    let configure = source.join("configure");
    require_file(&configure, "OpenConnect configure script");
    if !build.join("Makefile").is_file() {
        println!(
            "cargo:warning=configuring OpenConnect 9.20 {} library for {}",
            mode.as_str(),
            context.target
        );
        let compiler = native_compiler(context, platform);
        let archiver = platform.native_archiver(context);
        let ranlib = platform.native_ranlib(context);
        let mut openssl_libs = dependencies.openssl.ldflags();
        let mut libxml2_libs = dependencies.libxml2.ldflags();
        platform.adjust_configure_libraries(
            context,
            mode,
            native_shims,
            &mut openssl_libs,
            &mut libxml2_libs,
        );
        let mut command = Command::new(&configure);
        command
            .current_dir(&build)
            .arg(format!("--srcdir={}", source.display()))
            .arg(format!("--prefix={}", prefix.display()))
            .args([
                "--disable-maintainer-mode",
                "--disable-nls",
                "--without-gnutls",
                "--without-libproxy",
                "--without-stoken",
                "--without-libpcsclite",
                "--without-libpskc",
                "--without-gssapi",
                "--without-lz4",
                "--with-external-browser=no",
                "--with-vpnc-script=/usr/local/share/vpnc-scripts/vpnc-script",
                "--disable-dependency-tracking",
                "--disable-silent-rules",
                "--disable-symvers",
            ])
            .args(match mode {
                LinkMode::Static => ["--disable-shared", "--enable-static"],
                LinkMode::Dynamic => ["--enable-shared", "--disable-static"],
            })
            .env("CC", compiler.path())
            .env("AR", archiver)
            .env("RANLIB", ranlib)
            .env(
                "CFLAGS",
                compiler_flags(context, platform, &compiler, &config_include, dependencies),
            )
            .env("OPENSSL_CFLAGS", dependencies.openssl.cflags())
            .env("OPENSSL_LIBS", openssl_libs)
            .env("LIBXML2_CFLAGS", dependencies.libxml2.cflags())
            .env("LIBXML2_LIBS", libxml2_libs)
            .env("ZLIB_CFLAGS", dependencies.zlib.cflags())
            .env("ZLIB_LIBS", dependencies.zlib.ldflags())
            .env("PKG_CONFIG_LIBDIR", out.join("empty-pkgconfig"))
            .env("PATH", host_tool_path())
            .env_remove("PKG_CONFIG_PATH");
        if let Some(linker) = target_tool_override("LD", &context.target) {
            command.env("LD", linker);
        }
        if !context.is_native() {
            command.arg(format!("--host={}", platform.autoconf_host(context)));
        }
        run(&mut command, "configure OpenConnect");
    }

    // Keep a Cargo-owned config include separate from Automake's stamp-h1.
    // Some out-of-tree libtool combinations remove the top-level config.h
    // while resolving that stamp for a direct `libopenconnect.la` target.
    let mut command = Command::new("./config.status");
    command.current_dir(&build).arg(format!(
        "--header=cargo-config/config.h:{}",
        source.join("config.h.in").display()
    ));
    command.env("PATH", host_tool_path());
    run(&mut command, "generate OpenConnect config.h");
    require_file(
        &config_include.join("config.h"),
        "generated OpenConnect config header",
    );
    platform.post_configure(context, mode, &build);
    install_release_version_source(context, &build);

    compile_openconnect(context, platform, &build, mode);
    fs::write(&stamp, config).expect("failed to write native build stamp");
    build.join(".libs")
}

fn install_release_version_source(context: &BuildContext, build: &Path) {
    let source = context
        .manifest
        .join(OPENCONNECT_RELEASE_OVERLAY)
        .join("version.c");
    let contents = fs::read(&source)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", source.display()));
    let destination = build.join("version.c");
    // Use a fresh build-tree timestamp so Automake never regenerates the
    // pinned release version through version.sh in the metadata-free staged
    // source tree (which would produce `v9.20-unknown`).
    fs::write(&destination, contents)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", destination.display()));
}

fn compile_openconnect(
    context: &BuildContext,
    platform: &dyn PlatformBuild,
    build: &Path,
    mode: LinkMode,
) {
    println!(
        "cargo:warning=compiling OpenConnect 9.20 {} library from pinned source for {}",
        mode.as_str(),
        context.target
    );
    let make = env::var_os("MAKE").unwrap_or_else(|| OsString::from("make"));
    let mut command = Command::new(make);
    command
        .current_dir(build)
        .arg(format!(
            "-j{}",
            env::var("NUM_JOBS").unwrap_or_else(|_| "1".to_owned())
        ))
        .arg("libopenconnect.la")
        .env("PATH", host_tool_path());
    if platform.make_requires_no_undefined(mode) {
        // Android APK native-library entries must end in `.so`, so suppress
        // ELF versioning there. MinGW libtool requires the same no-undefined
        // marker before it will emit a DLL instead of silently falling back
        // to a static archive.
        command.arg("libopenconnect_la_LDFLAGS=-no-undefined");
    }
    run(&mut command, "compile OpenConnect");
}

fn reset_native_build_if_changed(build: &Path, prefix: &Path, stamp: &Path, config: &str) {
    if fs::read_to_string(stamp).ok().as_deref() == Some(config) {
        return;
    }
    if build.is_dir() {
        fs::remove_dir_all(build).expect("failed to reset native build directory");
    }
    if prefix.is_dir() {
        fs::remove_dir_all(prefix).expect("failed to reset native install directory");
    }
}

pub fn native_compiler(context: &BuildContext, platform: &dyn PlatformBuild) -> cc::Tool {
    let mut build = cc::Build::new();
    build
        .target(&context.target)
        .host(&context.host)
        .opt_level(2)
        .warnings(false)
        .cargo_metadata(false);
    platform.configure_compiler(context, &mut build);
    build.get_compiler()
}

fn compiler_flags(
    context: &BuildContext,
    platform: &dyn PlatformBuild,
    compiler: &cc::Tool,
    config_include: &Path,
    dependencies: &Dependencies,
) -> OsString {
    let mut flags = compiler
        .args()
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    platform.extend_compiler_flags(context, dependencies, &mut flags);
    if env::var_os(REDIECT_TUN_DNS_FEATURE_ENV).is_some() {
        flags.push("-DOPENCONNECT_REDIECT_TUN_DNS=1".to_owned());
    }
    if let Some(extra) = env_os("CFLAGS") {
        flags.push(extra.to_string_lossy().into_owned());
    }
    flags.push(format!("-I{}", shell_escape(config_include.as_os_str())));
    OsString::from(flags.join(" "))
}

fn build_configuration(
    context: &BuildContext,
    platform: &dyn PlatformBuild,
    mode: LinkMode,
    dependencies: &Dependencies,
) -> String {
    format!(
        "native_build_revision=14\nopenconnect_commit={OPENCONNECT_COMMIT}\nplatform={}\ntarget={}\nhost={}\nmode={}\nvendored_libxml2={}\nrediect_tun_dns={}\nlinker={:?}\nopenssl={:?}\nlibxml2={:?}\nzlib={:?}\n",
        platform.configuration_tag(context),
        context.target,
        context.host,
        mode.as_str(),
        env::var_os("CARGO_FEATURE_VENDORED_LIBXML2").is_some(),
        env::var_os(REDIECT_TUN_DNS_FEATURE_ENV).is_some(),
        target_tool_override("LD", &context.target),
        dependencies.openssl,
        dependencies.libxml2,
        dependencies.zlib
    )
}

fn run(command: &mut Command, action: &str) {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("failed to {action}: {error}"));
    if !output.status.success() {
        panic_command(action, &output);
    }
}

fn panic_command(action: &str, output: &Output) -> ! {
    panic!(
        "failed to {action} (status {}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn require_native_library(directory: &Path, platform: &dyn PlatformBuild, mode: LinkMode) {
    let exists = match mode {
        LinkMode::Static => directory.join("libopenconnect.a").is_file(),
        LinkMode::Dynamic => platform.dynamic_library_exists(directory),
    };
    assert!(
        exists,
        "OpenConnect {} library was not produced in {}",
        mode.as_str(),
        directory.display()
    );
}

fn joined_flags<'a>(flags: impl Iterator<Item = (&'a str, &'a OsStr)>) -> OsString {
    OsString::from(
        flags
            .map(|(prefix, value)| format!("{prefix}{}", shell_escape(value)))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

pub fn shell_escape(value: &OsStr) -> String {
    value
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace(' ', "\\ ")
}

fn host_tool_path() -> OsString {
    let inherited = env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/sbin"),
        PathBuf::from("/sbin"),
    ];
    if cfg!(target_os = "macos") {
        paths.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
    }
    paths.extend(env::split_paths(&inherited));
    env::join_paths(paths).expect("host build PATH contains an invalid entry")
}

pub fn target_tool_override(tool: &str, target: &str) -> Option<PathBuf> {
    let underscored = target.replace('-', "_");
    let cargo_style = format!("{}_{}", target.to_uppercase().replace('-', "_"), tool);
    [
        format!("{tool}_{target}"),
        format!("{tool}_{underscored}"),
        cargo_style,
        format!("TARGET_{tool}"),
        tool.to_owned(),
    ]
    .into_iter()
    .find_map(|variable| env::var_os(variable).map(PathBuf::from))
}

fn env_os(name: &str) -> Option<OsString> {
    let target = env::var("TARGET").ok()?;
    let prefixed = format!("{}_{}", target.to_uppercase().replace('-', "_"), name);
    env::var_os(prefixed).or_else(|| env::var_os(name))
}

pub fn require_file(path: &Path, description: &str) {
    assert!(
        path.is_file(),
        "{description} not found at {}",
        path.display()
    );
}
