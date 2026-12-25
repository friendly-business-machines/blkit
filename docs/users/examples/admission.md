# Course admission

Decide whether an applicant can enter a course with limited places. A borderline score creates a review request. A favourable decision still depends on available seats.

## Policy and inputs

| Priority | Condition | Outcome |
| --- | --- | --- |
| 1 | Score outside 0–100 or negative seat count | Invalid application |
| 2 | Missing prerequisites or score below 65 | Decline |
| 3 | Score from 65 up to 80, exclusive of 80 | Ask a reviewer |
| 4 | Qualified with no seats | Waitlist |
| 5 | Qualified with a place | Admit |

Set `qualified` from a verified prerequisite check. Supply `score` as a decimal and `seats` as a whole-number snapshot. A reviewer can approve the academic exception or decline it. After approval, the same capacity rule applies.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → screen → route ── automatic → done
                      └── review → resolve → reviewed
```

The start supplies a qualified applicant with 65 points and one place. The FIRST table skips the first two rules. The third returns `review`, which selects the human branch. The reviewer replies with a Boolean. The binding from `review.approved` passes that answer to `resolve`. With approval and a place left, the final decision is `admit`.

An admissions service must reserve a place atomically. A place may have gone to another applicant during review. Recheck availability at reservation time and handle a failed reservation explicitly.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
admission/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "admission"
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
  output qualified: Bool;
  output score: Number;
  output seats: Number;
}

decision_task screen {
  input qualified: Bool;
  input score: Number;
  input seats: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input ready: Bool = qualified;
    input mark: Number = score;
    input places: Number = seats;
    output choice: String;
    rule mark < 0 or mark > 100 or places < 0 -> "invalid";
    rule ready == false or mark < 65 -> "decline";
    rule mark < 80 -> "review";
    rule places == 0 -> "waitlist";
    default "admit";
  }
}

xor_split route {}
input_request review {
  prompt "Admit applicant?";
  output approved: Bool;
}

decision_task resolve {
  input qualified: Bool;
  input score: Number;
  input seats: Number;
  input approved: Bool;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input yes: Bool = approved;
    input places: Number = seats;
    output choice: String;
    rule yes == false -> "decline";
    rule places == 0 -> "waitlist";
    default "admit";
  }
}

end_event done { input result: String; }

process run {
  flow start -> screen;
  flow screen -> route;
  flow route -> review when screen.result == "review";
  flow route -> done else;
  flow review -> resolve;
  flow resolve -> reviewed;

  bind start.qualified -> screen.qualified;
  bind start.score -> screen.score;
  bind start.seats -> screen.seats;
  bind screen.result -> done.result;
  bind start.qualified -> resolve.qualified;
  bind start.score -> resolve.score;
  bind start.seats -> resolve.seats;
  bind review.approved -> resolve.approved;
  bind resolve.result -> reviewed.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/admission-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"qualified":true,"score":"65","seats":"1"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Admit applicant?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Admit applicant?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"admit"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"qualified":true,"score":"65","seats":"1"},"replies":[{"prompt":"Admit applicant?","body":{"approved":true}}],"result":"admit"},
    {"input":{"qualified":true,"score":"65","seats":"1"},"replies":[{"prompt":"Admit applicant?","body":{"approved":false}}],"result":"decline"},
    {"input":{"qualified":true,"score":"64.99","seats":"1"},"result":"decline"},
    {"input":{"qualified":true,"score":"80","seats":"1"},"result":"admit"},
    {"input":{"qualified":true,"score":"80","seats":"0"},"result":"waitlist"},
    {"input":{"qualified":true,"score":"65","seats":"0"},"replies":[{"prompt":"Admit applicant?","body":{"approved":true}}],"result":"waitlist"},
    {"input":{"qualified":false,"score":"98","seats":"1"},"result":"decline"},
    {"input":{"qualified":true,"score":"101","seats":"1"},"result":"invalid"},
    {"input":{"qualified":true,"score":false,"seats":"1"},"invalid":true}
  ],
  "exercise": {"from":"mark < 80","to":"mark < 85","input":{"qualified":true,"score":"80","seats":"1"},"replies":[{"prompt":"Admit applicant?","body":{"approved":false}}],"result":"decline"}
}
```

## Change the rule

Raise the automatic admission threshold from 80 to 85. A score of 80 now needs a reply. A refusal ends the process with a decline. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If no request appears, inspect the prerequisite and the exact score. A score of 64.99 fails before review and exactly 80 normally bypasses it. If an approved applicant is waitlisted, inspect the seat count originally submitted.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
