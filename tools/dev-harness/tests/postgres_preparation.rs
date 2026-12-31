// Compile the same preparation contract against the harness's test-only dependencies.
#[path = "../../../crates/blkit-cli/tests/postgres_admin/postgres_preparation.rs"]
mod canonical_preparation;
#[path = "../../../crates/blkit-cli/tests/support/postgres.rs"]
mod postgres_fixture;
