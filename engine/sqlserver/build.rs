// The hash of this crate's sources and manifest, whose pinned parser reads every statement, which
// its fingerprint combines with core's (`src/lib.rs`).
fn main() {
    reylo_engine_build::emit("REYLO_ENGINE_SQLSERVER_HASH", &["build.rs", "Cargo.toml", "src"]);
}
