//! Exercise production binding resolution while keeping dispatch in the local
//! handoff harness. No provider client can escape this function.
use blkit_core::{
    compiled_graph::IntoExecutables,
    inference::{
        Contract,
        worker::{Binding, CloudIdentity, remote},
    },
    postgres_config::EffectivePostgresConfig,
};

pub fn deployment(
    definitions: impl IntoExecutables,
    contract: &Contract,
    scenario: &str,
) -> (Binding, Option<CloudIdentity>) {
    let token = tempfile::NamedTempFile::new().unwrap();
    let key = if matches!(scenario, "original" | "azure" | "bedrock") {
        "first-sentinel"
    } else {
        "rotated-sentinel"
    };
    std::fs::write(token.path(), key).unwrap();
    let (backend, origin) = match scenario {
        "backend" => ("anthropic", "https://api.anthropic.com"),
        "origin" => ("openai", "https://second.test"),
        "azure" | "deployment" | "entra" | "azure_rotation" => {
            ("azure_openai", "https://sample.openai.azure.com")
        }
        "bedrock" | "aws_rotation" => {
            ("bedrock", "https://bedrock-runtime.us-east-1.amazonaws.com")
        }
        "region" => ("bedrock", "https://bedrock-runtime.us-west-2.amazonaws.com"),
        _ => ("openai", "https://first.test"),
    };
    let mut settings = vec![
        ("BLKIT_AI_ALLOWED_ORIGINS", origin),
        ("BLKIT_AI_ANALYSIS_ORIGIN", origin),
        ("BLKIT_AI_ANALYSIS_BACKEND", backend),
    ];
    let path = token.path().to_str().unwrap();
    if backend == "bedrock" {
        let document =
            serde_json::json!({"access_key_id":"EXAMPLEACCESSKEY0000","secret_access_key":key});
        std::fs::write(path, document.to_string()).unwrap();
        let model = "anthropic.claude-example-v1:0";
        settings.extend([
            ("BLKIT_AI_ANALYSIS_AUTH", "sigv4"),
            (
                "BLKIT_AI_ANALYSIS_REGION",
                if scenario == "region" {
                    "us-west-2"
                } else {
                    "us-east-1"
                },
            ),
            ("BLKIT_AI_ANALYSIS_MODEL", model),
            ("BLKIT_AI_ANALYSIS_ALLOWED_MODELS", model),
            ("BLKIT_AI_ANALYSIS_CREDENTIALS_FILE", path),
        ]);
    } else {
        settings.extend([
            ("BLKIT_AI_ANALYSIS_KEY_ORIGIN", origin),
            ("BLKIT_AI_ANALYSIS_KEY_FILE", path),
            (
                "BLKIT_AI_ANALYSIS_MODEL",
                if scenario == "deployment" {
                    "replacement"
                } else {
                    "synthetic"
                },
            ),
        ]);
        if backend == "azure_openai" {
            settings.push((
                "BLKIT_AI_ANALYSIS_AUTH",
                if scenario == "entra" {
                    "entra_token"
                } else {
                    "api_key"
                },
            ));
        }
    }
    if backend == "openai" {
        settings.push(("BLKIT_AI_ANALYSIS_AUTH", "bearer"));
        if scenario == "protocol" {
            settings.push(("BLKIT_AI_ANALYSIS_PROTOCOL", "chat-completions"))
        }
    }
    let config = EffectivePostgresConfig::from_iter(None, settings).unwrap();
    let adapter = remote(&definitions.executables(), &config)
        .unwrap()
        .resolve(contract)
        .unwrap();
    let binding = (adapter.binding(), adapter.cloud_identity().cloned());
    let encoded = serde_json::to_string(&binding).unwrap();
    assert!(
        !encoded.contains(key) && !encoded.contains(path) && !encoded.contains("EXAMPLEACCESSKEY")
    );
    binding
}
