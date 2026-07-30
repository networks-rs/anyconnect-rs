# Vendored libxml2 source

This directory contains the libxml2 sources and headers required to build the
static OpenHarmony dependency used by OpenConnect.

- Release: 2.15.3
- Repository: <https://gitlab.gnome.org/GNOME/libxml2>
- Archive: <https://download.gnome.org/sources/libxml2/2.15/libxml2-2.15.3.tar.xz>
- SHA-256: `78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07`
- License: MIT (`Copyright`)

The static configuration retains the tree, XML/HTML parser, URI, validation,
serialization, SAX1, push parser, threads, and built-in ISO-8859 support used
by OpenConnect. Canonicalization, catalogs, debug helpers, iconv, ICU,
loadable modules, patterns, readers, regular expressions, schemas,
Schematron, writers, XInclude, XPath/XPointer, HTTP compatibility stubs, and
zlib are disabled. Programs, tests, documentation, Python bindings, and other
files not used to compile the library are omitted from the Cargo package.

`include/libxml/xmlversion.h` and `config/ohos/config.h` record that
configuration. The build uses the OpenHarmony compiler and archiver selected
by `anyconnect-sys`; it performs no network access and does not require CMake.
