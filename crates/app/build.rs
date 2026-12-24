//! On Windows, puts the icon and the version of the app in the binary.

const RESOURCE: &str = "../../packaging/windows/oxabl-schema.rc";

fn main() {
    println!("cargo::rerun-if-changed={RESOURCE}");
    println!("cargo::rerun-if-changed=../../packaging/icon/oxabl-schema.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let mut parts = version.split('.');
    let mut next = || parts.next().unwrap_or("0").to_owned();
    let macros = [
        format!("OXS_VERSION_MAJOR={}", next()),
        format!("OXS_VERSION_MINOR={}", next()),
        format!("OXS_VERSION_PATCH={}", next()),
        format!("OXS_VERSION_TEXT=\"{version}\""),
    ];
    if let Err(error) = embed_resource::compile(RESOURCE, &macros).manifest_optional() {
        panic!("cannot put the icon and version in the Windows binary: {error}");
    }
}
