use std::{any::Any, panic};

#[cfg(target_os = "android")]
use std::ffi::c_void;

/// Exercises native initialization, protocol discovery and client ownership.
#[unsafe(no_mangle)]
pub extern "C" fn anyconnect_rs_mobile_e2e_run() -> i32 {
    match panic::catch_unwind(run_all) {
        Ok(()) => 0,
        Err(payload) => {
            eprintln!(
                "anyconnect-rs mobile E2E failed: {}",
                panic_message(payload.as_ref())
            );
            1
        }
    }
}

/// JNI entry used by the deliberately small Android test application.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_southorange_anyconnect_e2e_MainActivity_runAnyconnectE2e(
    _environment: *mut c_void,
    _activity: *mut c_void,
) -> i32 {
    anyconnect_rs_mobile_e2e_run()
}

fn run_all() {
    let version = anyconnect::version();
    assert_eq!(version, "v9.20");

    let protocols = anyconnect::supported_protocols().expect("query supported protocols");
    assert!(
        protocols
            .iter()
            .any(|protocol| protocol.name == "anyconnect")
    );

    let client = anyconnect::Client::builder()
        .url("https://vpn.example.test:4443/group")
        .build()
        .expect("construct client");
    assert_eq!(client.protocol().as_deref(), Some("anyconnect"));
    assert_eq!(client.dns_name().as_deref(), Some("vpn.example.test"));
    assert_eq!(client.port(), 4443);
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}
