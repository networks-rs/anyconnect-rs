#[path = "build/common.rs"]
mod common;
#[path = "build/platform/mod.rs"]
mod platform;

fn main() {
    let context = common::BuildContext::from_env();
    let platform = platform::select(&context);
    common::build(&context, platform.as_ref());
}
