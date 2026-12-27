//! Exercise production binding resolution while keeping dispatch in the local
//! handoff harness. No provider client can escape this function.
use blkit_core::{
    compiled_graph::IntoExecutables,
    inference::{
        Contract,
        worker::{Binding, remote},
    },
    postgres_config::EffectivePostgresConfig,
};

pub fn deployment(
    definitions: impl IntoExecutables,
    contract: &Contract,
    scenario: &str,
) -> Binding {
    let token = tempfile::NamedTempFile::new().unwrap();
    let key = if scenario == "original" {
        "first-sentinel"
    } else {
        "rotated-sentinel"
    };
    std::fs::write(token.path(), key).unwrap();
    let (backend, origin) = match scenario {
        "backend" => ("anthropic", "https://api.anthropic.com"),
        "origin" => ("openai", "https://second.test"),
        _ => ("openai", "https://first.test"),
    };
    let mut settings = vec![
        ("BLKIT_AI_ALLOWED_ORIGINS", origin),
        ("BLKIT_AI_ANALYSIS_ORIGIN", origin),
        ("BLKIT_AI_ANALYSIS_KEY_ORIGIN", origin),
        ("BLKIT_AI_ANALYSIS_KEY_FILE", token.path().to_str().unwrap()),
        ("BLKIT_AI_ANALYSIS_MODEL", "synthetic"),
        ("BLKIT_AI_ANALYSIS_BACKEND", backend),
    ];
    if backend == "openai" {
        settings.push(("BLKIT_AI_ANALYSIS_AUTH", "bearer"));
        if scenario == "protocol" {
            settings.push(("BLKIT_AI_ANALYSIS_PROTOCOL", "chat-completions"))
        }
    }
    let config = EffectivePostgresConfig::from_iter(None, settings).unwrap();
    let binding = remote(&definitions.executables(), &config)
        .unwrap()
        .resolve(contract)
        .unwrap()
        .binding();
    let encoded = serde_json::to_string(&binding).unwrap();
    assert!(!encoded.contains(key));
    binding
}
