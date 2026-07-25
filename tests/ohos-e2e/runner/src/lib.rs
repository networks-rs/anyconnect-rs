use std::{
    any::Any,
    fs,
    panic::{self, AssertUnwindSafe},
    path::Path,
};

use anyconnect::Client;

const RESULT_DIRECTORY: &str = "/data/storage/el2/base/files";
const RESULT_FILE: &str = "/data/storage/el2/base/files/anyconnect-rs-e2e.txt";

#[unsafe(no_mangle)]
pub extern "C" fn anyconnect_rs_ohos_e2e_run() -> i32 {
    let _ = fs::create_dir_all(RESULT_DIRECTORY);
    write_result("RUNNING\n");

    let outcome = panic::catch_unwind(AssertUnwindSafe(run_all));
    match outcome {
        Ok(()) => {
            write_result("PASS\n");
            0
        }
        Err(payload) => {
            write_result(&format!("FAIL: {}\n", panic_message(payload.as_ref())));
            1
        }
    }
}

fn run_all() {
    anyconnect::init().expect("initialize OpenSSL/OpenConnect");
    assert!(!anyconnect::version().is_empty());
    assert!(
        anyconnect::supported_protocols()
            .expect("query compiled protocols")
            .iter()
            .any(|protocol| protocol.name == "anyconnect")
    );

    let client = Client::builder()
        .url("https://vpn.example.test:4443/tenant")
        .build()
        .expect("construct safe client");
    assert_eq!(client.protocol().as_deref(), Some("anyconnect"));
    assert_eq!(client.hostname().as_deref(), Some("vpn.example.test"));
    assert_eq!(client.port(), 4443);
    assert!(Client::builder().url("https://bad\0url").build().is_err());
}

fn write_result(contents: &str) {
    eprintln!("anyconnect-rs OHOS E2E: {}", contents.trim());
    let _ = fs::write(Path::new(RESULT_FILE), contents);
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}
