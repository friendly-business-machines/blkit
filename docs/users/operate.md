# Choose a target and operate it

Start with the [first project](start.md). Keep its business source intact as you change where the process runs. Take a backup and rehearse the deployment in an isolated environment first.

## Decide what to build

Choose one `build_target` under `[project]` in `blkit.toml`. Set `persistence` only for `api-worker`. Each row below assumes the project name `firstorder`.

| Target | What to ship | How to check it |
| --- | --- | --- |
| `crate` | Rust library for an existing application | Import it into a Rust consumer, inspect `named_graph_definitions()` and run a case. The host chooses storage. |
| `api-worker`, local | `firstorder-api-worker` with a writable database path and attachments directory | Submit a case, restart with the same database and read the result. |
| `api-worker`, remote | `firstorder-api-worker` with both PostgreSQL roles and cloud storage | Submit and poll a case through the combined service. |
| `api-worker-split` | Independent `firstorder-api` and `firstorder-worker` executables | Register the worker, submit through the API and observe completion. |
| `api-only` | Graph-free `firstorder-api` | Check admission with a matching live worker. No business source is required here. |
| `worker-only` | `firstorder-worker` with the compiled graphs | Check registration and processing against the shared database. |

For remote operation provision private object storage even for JSON-only requests. The API and worker must agree on the location. Plan database connections for each role across all replicas, with extra capacity for listeners and maintenance.

## Build separate services

Change the target to `api-worker-split`, remove the persistence setting and build both manifests from the project root.

```sh
blkit transpile
cargo build --release --manifest-path .blkit/Cargo.toml
cargo build --release --manifest-path .blkit/api/Cargo.toml
```

Preserve the matching core source path on the build machine when the CLI came from a checkout. Use Cargo's build output to locate both executables. With an absolute `CARGO_TARGET_DIR`, both are under its `release/` directory. Deploy the binaries to their respective hosts. The worker includes the business logic. The API accepts requests for registered processes.

## Prepare PostgreSQL

Use a dedicated existing database and the matching CLI. Agree role ownership, backups and grants with the database administrator. Use a restricted provisioning environment file like the following. Each URL file contains a single PostgreSQL URL with that role's credentials. Mount the private CA certificate if required by your network.

```text
BLKIT_ADMIN_DATABASE_URL_FILE=/run/secrets/blkit-admin-url
BLKIT_API_DATABASE_URL_FILE=/run/secrets/blkit-api-url
BLKIT_WORKER_DATABASE_URL_FILE=/run/secrets/blkit-worker-url
BLKIT_POSTGRES_CA_FILE=/run/config/corporate-ca.pem
```

Use the same explicit host, port and database in all three URLs. For the `blkit` role prefix, the API URL must use `blkit_api` and the worker URL must use `blkit_worker`. Supply a different nonempty password for each new login and URL-encode special characters in the passwords.

For an empty database, initialize the schema once.

```sh
blkit db init --env-file /run/secrets/blkit-provision.env --role-prefix blkit
```

For an existing managed deployment, stop writers and take a consistent backup before migrating. Omit the role prefix so BLKit uses the recorded one. A schema migration preserves checkpoint bytes. Before upgrading the runtime, finish any work whose checkpoint format the new runtime cannot read.

```sh
blkit db migrate --env-file /run/secrets/blkit-provision.env
```

Runtime services check the schema on startup. Keep the administrator URL out of both runtime environments. Inject only the corresponding URL file setting into each role. A combined remote service needs both runtime settings. Keep secret files private and out of Git and shell history. Use verified TLS for PostgreSQL.

## Start and verify

Inject storage configuration into both processes, with suitable provider credentials and permissions for each role. For an S3 deployment, replace the bucket placeholder with the same private bucket on both hosts.

```text
BLKIT_ATTACHMENT_BACKEND=s3
BLKIT_ATTACHMENT_BUCKET=REPLACE_PRIVATE_BUCKET
```

Run the worker first. The arguments limit active tasks to 32 and set the lease to 5,000 milliseconds. Start the API in a separate terminal or service. The example assumes the installed programs are on PATH.

```sh
firstorder-worker 32 5000
# On the API host
firstorder-api 127.0.0.1:3000
```

For a combined remote binary use `firstorder-api-worker 32 5000 127.0.0.1:3000`.
Place the API behind authenticated TLS ingress. Authorize every read, reply and cancellation against the instance and actor. Keep a restricted path from the ingress to the service.

Repeat the first project's POST and GET from the API host. Confirm the expected result, worker logs and exact `guide/1/run` identity. A 202 only confirms admission. Use [diagnostics](diagnose.md) to distinguish ongoing work, a missing reply and a failed instance.

## Roll out a rule change

1. Give changed semantics a new version and test both versions against known inputs. Deploy matching workers before directing new submissions to that version.
2. Keep old workers available for pending work and human replies. Observe outstanding requests, retries and deadlines before retiring a version.
3. If a rollout fails, direct new submissions back to the previous version. Leave a worker capable of finishing instances already created under the new identity.
4. After an interruption, inspect the durable state and retry policy. A worker can resume committed work. An uncommitted operation can run again. Use a stable business identifier to deduplicate external payments, provisioning and dispatch.
5. Cancellation can stop later steps. Reconcile effects that have already happened. Rehearse restoring the database and private attachment objects together.
