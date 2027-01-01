#[path = "../../packaging/windows/version.rs"]
mod windows_version;

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/windows/version.rs");
    windows_version::embed("verge-helper", "Verge Privileged Helper", None);
}
