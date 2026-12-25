# Insurance claim assessment

Assess a synthetic property loss under a simplified policy. Check coverage before asking for evidence and calculate the amount remaining after the deductible and limit.

## Policy and inputs

The policy service translates the incident date to a day number counting from the policy start. This example assumes a 365-day term. The first and last days are inclusive.

1. Decline out-of-period events before considering exclusions.
2. Stop excluded events before collecting evidence.
3. Request an evidence decision when the initial documents are incomplete.
4. For supported losses, subtract a 500.00 deductible, floor the result at zero and cap it at 2,000.00.

Use AUD throughout. The claimant supplies documents to a separate secure system. An authorized assessor verifies them. The workflow returns an assessment as decimal text or a reason code. No money moves.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
incident → coverage and exclusion check
         ├→ complete or ineligible → done
         └→ evidence request → decision → reviewed
```

Day 365 is inside the policy, the incident is covered and evidence is missing. The request pauses the instance. Approval unlocks the calculation. Subtract 500 from 3,000 to get 2,500. The limit removes another 500, leaving **2,000**. A refusal returns `decline`. Where evidence was supplied initially the first decision performs the same calculation immediately.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
claim/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "claim"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

end_event reviewed { input result: String; }

start_event start {
  output day: Number;
  output excluded: Bool;
  output evidence: Bool;
  output loss: Number;
}

decision_task screen {
  input day: Number;
  input excluded: Bool;
  input evidence: Bool;
  input loss: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input incident: Number = day;
    input blocked: Bool = excluded;
    input complete: Bool = evidence;
    input amount: Number = loss;
    output choice: String;
    rule incident < 1 or incident > 365 -> "outside";
    rule blocked -> "excluded";
    rule complete == false -> "evidence";
    default string(min([2000, max([0, amount - 500])]));
  }
}

xor_split route {}
input_request review {
  prompt "Evidence accepted?";
  output approved: Bool;
}

decision_task resolve {
  input day: Number;
  input excluded: Bool;
  input evidence: Bool;
  input loss: Number;
  input approved: Bool;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input yes: Bool = approved;
    input amount: Number = loss;
    output choice: String;
    rule yes == false -> "decline";
    default string(min([2000, max([0, amount - 500])]));
  }
}

end_event done { input result: String; }

process run {
  flow start -> screen;
  flow screen -> route;
  flow route -> review when screen.result == "evidence";
  flow route -> done else;
  flow review -> resolve;
  flow resolve -> reviewed;

  bind start.day -> screen.day;
  bind start.excluded -> screen.excluded;
  bind start.evidence -> screen.evidence;
  bind start.loss -> screen.loss;
  bind screen.result -> done.result;
  bind start.day -> resolve.day;
  bind start.excluded -> resolve.excluded;
  bind start.evidence -> resolve.evidence;
  bind start.loss -> resolve.loss;
  bind review.approved -> resolve.approved;
  bind resolve.result -> reviewed.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/claim-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"day":"365","excluded":false,"evidence":false,"loss":"3000"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Evidence accepted?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Evidence accepted?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"2000"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"day":"365","excluded":false,"evidence":false,"loss":"3000"},"replies":[{"prompt":"Evidence accepted?","body":{"approved":true}}],"result":"2000"},
    {"input":{"day":"365","excluded":false,"evidence":false,"loss":"3000"},"replies":[{"prompt":"Evidence accepted?","body":{"approved":false}}],"result":"decline"},
    {"input":{"day":"1","excluded":false,"evidence":true,"loss":"500"},"result":"0"},
    {"input":{"day":"365","excluded":false,"evidence":true,"loss":"500.01"},"result":"0.01"},
    {"input":{"day":"0","excluded":false,"evidence":false,"loss":"3000"},"result":"outside"},
    {"input":{"day":"366","excluded":false,"evidence":false,"loss":"3000"},"result":"outside"},
    {"input":{"day":"365","excluded":true,"evidence":false,"loss":"3000"},"result":"excluded"},
    {"input":{"day":"365","excluded":false,"evidence":false,"loss":true},"invalid":true}
  ],
  "exercise": {"from":"incident > 365","to":"incident > 366","input":{"day":"366","excluded":false,"evidence":true,"loss":"3000"},"result":"2000"}
}
```

## Change the rule

Extend the example term to 366 days. Re-run the day 366 event with evidence available. The assessment now reaches the cap. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If the result is zero, check the deductible before investigating missing data. If the result is outside, verify the date conversion and remember that the first policy day is numbered one.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
