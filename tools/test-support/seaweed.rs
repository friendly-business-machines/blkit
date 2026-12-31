use std::process::Command;

// Keep the container alive for as long as callers need the endpoint.
pub async fn start() -> (blkit_test_containers::ObjectContainer, String) {
    let container = blkit_test_containers::seaweed().await;
    let host = std::env::var("BLKIT_TESTCONTAINERS_HOST")
        .unwrap_or(container.get_host().await.unwrap().to_string());
    let endpoint = format!(
        "http://{host}:{}",
        container.get_host_port_ipv4(8333).await.unwrap()
    );
    (container, endpoint)
}

pub fn configure(command: &mut Command, endpoint: &str) {
    command
        .env("BLKIT_ATTACHMENT_BACKEND", "s3")
        .env("BLKIT_ATTACHMENT_BUCKET", "my-bucket")
        .env("AWS_ACCESS_KEY_ID", "admin")
        .env("AWS_SECRET_ACCESS_KEY", "secret")
        .env("AWS_DEFAULT_REGION", "us-east-1")
        .env("AWS_ENDPOINT", endpoint)
        .env_remove("AWS_ENDPOINT_URL_S3")
        .env("AWS_ALLOW_HTTP", "true");
}
