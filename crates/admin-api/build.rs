//! Compiles `proto/` with protox. What the wire protocol already defines is taken from `oniontato-protocol`.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    let files = protox::compile(
        ["proto/oniontato/admin/v1/admin.proto"],
        ["proto", "../protocol/proto"],
    )?;
    // `server.json` is `ServerConfig` as text that people edit: only these types are also serde's.
    const SERDE: &str = "#[derive(serde::Serialize, serde::Deserialize)]";
    let mut config = prost_build::Config::new();
    config.extern_path(".oniontato.v2", "::oniontato_protocol");
    for name in [
        "ServerConfig",
        "AutomaticCertificate",
        "CertificateFiles",
        "BackupInfo",
    ] {
        config.type_attribute(format!(".oniontato.admin.v1.{name}"), SERDE);
    }
    config.type_attribute(
        ".oniontato.admin.v1.ServerConfig.certificate",
        "#[serde(tag = \"kind\", rename_all = \"snake_case\")]",
    );
    config.field_attribute(
        ".oniontato.admin.v1.ServerConfig.dashboard_access",
        "#[serde(with = \"crate::access_text\")]",
    );
    config.field_attribute(
        ".oniontato.admin.v1.ServerConfig.tunnel",
        "#[serde(default, with = \"crate::tunnel_text\")]",
    );
    config.field_attribute(
        ".oniontato.admin.v1.ServerConfig.direct",
        "#[serde(default, with = \"crate::direct_text\")]",
    );
    // What may be left out of the file, as the settings that have no value are.
    for field in ["public_origins", "keep_address_private"] {
        config.field_attribute(
            format!(".oniontato.admin.v1.ServerConfig.{field}"),
            "#[serde(default)]",
        );
    }
    config.compile_fds(files)?;
    Ok(())
}
