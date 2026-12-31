#![cfg(feature = "remote-persistence")]

// Compile the same preparation contract against core's test-only dependencies.
#[path = "../../blkit-cli/tests/postgres_admin/postgres_preparation.rs"]
mod canonical_preparation;
#[path = "../../blkit-cli/tests/support/postgres.rs"]
mod postgres_fixture;
