fn main() {
    // Rebuild the embedded migrator when a new SQL file is added.
    println!("cargo::rerun-if-changed=migrations");
}
