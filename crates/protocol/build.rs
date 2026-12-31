//! Compiles `proto/` with protox, so nobody has to install protoc.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    let files = protox::compile(
        [
            "proto/oniontato/v2/frame.proto",
            "proto/oniontato/v2/content.proto",
            "proto/oniontato/v2/tunnel.proto",
        ],
        ["proto"],
    )?;
    prost_build::Config::new().bytes(["."]).compile_fds(files)?;
    Ok(())
}
