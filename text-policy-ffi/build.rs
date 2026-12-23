//! Give the Linux shared library its major-version name, `libtext_policy_ffi.so.1`, as its SONAME,
//! so a program linked against ABI 1 never loads a library of another major version. The ABI
//! guard (text-policy-ffi/abi/check_abi.py) checks that the number is `TP_ABI_VERSION_MAJOR`.

const ABI_MAJOR: u32 = 1;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libtext_policy_ffi.so.{ABI_MAJOR}");
    }
}
