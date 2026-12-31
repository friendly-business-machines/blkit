#[path = "support/managed_postgres.rs"]
mod managed_postgres;
#[path = "support/postgres.rs"]
mod postgres_fixture;

#[path = "postgres_admin/postgres_legacy.rs"]
mod postgres_legacy;
#[path = "postgres_admin/postgres_migrations.rs"]
mod postgres_migrations;
#[path = "postgres_admin/postgres_preparation.rs"]
mod postgres_preparation;
#[path = "postgres_admin/postgres_rehearsal.rs"]
mod postgres_rehearsal;
#[path = "postgres_admin/postgres_roles.rs"]
mod postgres_roles;
#[path = "postgres_admin/postgres_runtime_roles.rs"]
mod postgres_runtime_roles;
#[path = "postgres_admin/postgres_startup.rs"]
mod postgres_startup;
