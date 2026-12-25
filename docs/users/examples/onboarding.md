# Employee onboarding

Coordinate HR paperwork and IT equipment without forcing one team to wait for the other. The employee can start only once both teams respond and the role requirements are satisfied.

## Policy and inputs

Use an existing HR case ID outside this example to associate the instance with the right employee. Supply a Boolean `remote` flag and a verified role. Engineers and remote employees require equipment. An office administrator can use a shared workstation.

| HR paperwork | IT ready | Outcome |
| --- | --- | --- |
| Incomplete | Either answer | Blocked by HR |
| Complete | Yes | Ready |
| Complete | No | Blocked for a remote or engineering role, otherwise ready |

Both teams still reply for a shared workstation. IT provisions accounts outside this workflow. Restrict the two response routes to their respective teams in your application.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → assign ┬→ hr ─┐
               └→ it ─┴→ both → assess → done
```

The parallel split creates two requests for a remote engineer. The HR reply sets `paperwork` to true. After the GET shows just the IT request, stop the server, then run the same executable with the same database. Read the original instance again. Its IT request ID survives the restart.

The IT reply sets `equipment` to true. The join produces a Readiness record and the downstream table returns `ready`. Reverse the reply order in a new instance. The labels keep the two Boolean values in the right fields. The matrix's `pending` value counts open requests before the reply. The `restart` marker tells you when to restart before answering.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
onboarding/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "onboarding"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

Readiness = {paperwork: Bool, equipment: Bool};

start_event start {
  output remote: Bool;
  output role: String;
}

and_split assign {}
input_request hr { prompt "Paperwork complete?"; output ready: Bool; }
input_request it { prompt "Required equipment ready?"; output ready: Bool; }
and_join both {
  split assign;
  input paperwork: Bool;
  input equipment: Bool;
  output result: Readiness;
}

decision_task assess {
  input checks: Readiness;
  input remote: Bool;
  input role: String;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input hrReady: Bool = checks.paperwork;
    input itReady: Bool = checks.equipment;
    input offsite: Bool = remote;
    input job: String = role;
    output choice: String;
    rule hrReady == false -> "blocked by HR";
    rule itReady == false and (offsite or job == "engineer") -> "blocked by IT";
    default "ready";
  }
}

end_event done { input result: String; }

process run {
  flow start -> assign;
  flow assign -> hr as paperwork;
  flow assign -> it as equipment;
  flow hr -> both;
  flow it -> both;
  flow both -> assess;
  flow assess -> done;

  bind hr.ready -> both.paperwork;
  bind it.ready -> both.equipment;
  bind both.result -> assess.checks;
  bind start.role -> assess.role;
  bind start.remote -> assess.remote;
  bind assess.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/onboarding-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"remote":true,"role":"engineer"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Paperwork complete?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Paperwork complete?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"ready":true}'
curl -fsS "$instance" | jq '{status,requests,result}'

# Required equipment ready?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Required equipment ready?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"ready":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"ready"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"remote":true,"role":"engineer"},"replies":[{"prompt":"Paperwork complete?","body":{"ready":true},"pending":2},{"prompt":"Required equipment ready?","body":{"ready":true},"restart":true}],"result":"ready"},
    {"input":{"remote":true,"role":"engineer"},"replies":[{"prompt":"Required equipment ready?","body":{"ready":true},"pending":2},{"prompt":"Paperwork complete?","body":{"ready":true}}],"result":"ready"},
    {"input":{"remote":true,"role":"engineer"},"replies":[{"prompt":"Required equipment ready?","body":{"ready":true},"pending":2},{"prompt":"Paperwork complete?","body":{"ready":false}}],"result":"blocked by HR"},
    {"input":{"remote":true,"role":"engineer"},"replies":[{"prompt":"Paperwork complete?","body":{"ready":true},"pending":2},{"prompt":"Required equipment ready?","body":{"ready":false}}],"result":"blocked by IT"},
    {"input":{"remote":false,"role":"admin"},"replies":[{"prompt":"Required equipment ready?","body":{"ready":false},"pending":2},{"prompt":"Paperwork complete?","body":{"ready":true}}],"result":"ready"},
    {"input":{"remote":"no","role":"engineer"},"invalid":true}
  ],
  "exercise": {"from":"job == \"engineer\"","to":"job == \"engineer\" or job == \"admin\"","input":{"remote":false,"role":"admin"},"replies":[{"prompt":"Paperwork complete?","body":{"ready":true},"pending":2},{"prompt":"Required equipment ready?","body":{"ready":false}}],"result":"blocked by IT"}
}
```

## Change the rule

Give office administrators dedicated equipment too. A negative IT reply now blocks that employee even though HR has approved. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

A single reply cannot complete this process. Fetch the current request list and select by prompt. If both requests appear after a restart, check the database path, instance ID and whether the first reply returned 202.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
