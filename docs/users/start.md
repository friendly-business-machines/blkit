# Run your first process

Build a local shipping desk that tags orders of 100 or more for free shipping.
You will see the result over HTTP, then change the threshold and verify the difference.

## Install the CLI

Use a shell with Git, Rust and Cargo, curl and jq. These instructions use
the unreleased CLI and runtime from the same BLKit checkout. Make sure Cargo’s
installation directory (usually `$HOME/.cargo/bin`) is on your PATH.
Start in the repository root. After installation, move up one directory so
`firstorder` sits outside BLKit’s Cargo workspace.

```sh
cargo install --path crates/blkit-cli
blkit --version
cd ..
blkit init firstorder
cd firstorder
```

Keep the checkout available. The generated Cargo manifest points at its runtime.
The first build needs access to the Rust dependencies. You can run this project
without PostgreSQL or cloud credentials.

## Define what to ship

Check the generated `blkit.toml` against this file.

```toml
[project]
name = "firstorder"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

Replace the starter `main.bl` with this entire file. The two lines beginning with
`bind` transfer the order amount and the Boolean decision. The `flow`
lines control when the decision runs.

```bl
namespace guide;
version "1";

start_event start { output amount: Number; }
decision_task qualify {
  input amount: Number;
  output result: Bool = free;
  literal_expression free {
    output result: Bool;
    expression amount >= 100;
  }
}
end_event done { input result: Bool; }

process run {
  flow start -> qualify;
  flow qualify -> done;
  bind start.amount -> qualify.amount;
  bind qualify.result -> done.result;
}
```

## Build and start

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/firstorder-api-worker" local.db 4 127.0.0.1:3000
```

Transpilation checks the source and writes a Rust project. Cargo builds the executable.
Keep this terminal open. The server stores progress in `local.db` and limits concurrent
tasks to four. Keep the unauthenticated development API on loopback.

## Submit and observe

In another terminal, submit an order of exactly 100. BLKit encodes decimal numbers as JSON strings.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"amount":"100"}' | jq -er .id)
curl -fsS "$base/instances/$id" | jq '{id,status,result}'
```

HTTP 202 means BLKit has stored the request. Repeat the GET until `status` is
`completed`. The result is `true` because the comparison includes equality.
If curl cannot connect, check the first terminal for a build error or a port conflict.

## Check your results

Use each `input` object as the entire POST body. Compare `result` after completion.
The invalid request should return HTTP 400. The final case belongs to the exercise.

```json
{
  "cases": [
    {"input":{"amount":"100"},"result":true},
    {"input":{"amount":"99.99"},"result":false},
    {"input":{"amount":false},"invalid":true}
  ],
  "exercise":{"from":">= 100","to":">= 120","input":{"amount":"100"},"result":false}
}
```

## Change the threshold

Stop the server with Ctrl+C. Replace `>= 100` with `>= 120` in `main.bl`.
Repeat the three build and start commands, then submit the same order as a new
instance. It now returns `false`. The earlier completed instance retains its result.
Keep the original ID if you want to compare them. Use a new process version for a
real rollout with outstanding work.

Next, [model more complex rules](model.md), [diagnose an instance](diagnose.md) or [compare deployment options](operate.md).
