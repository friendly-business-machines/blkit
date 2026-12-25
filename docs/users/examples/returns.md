# Product return and refund

Authorize a return, wait for inspection and calculate the remaining refundable amount. A previous goodwill credit can reduce the refund even when no physical unit has been returned.

## Policy and inputs

Track the physical and financial limits separately. Use nonnegative days since delivery, positive requested units, remaining returnable units and AUD amounts after discounts. The order service must verify the order and customer before starting.

| Check | Outcome |
| --- | --- |
| More than 30 days since delivery | Expired |
| No units requested or more than remain | Quantity rejected |
| Eligible | Authorize inspection |
| Inspection fails | Decline |
| Inspection passes | Lesser of net value and remaining credit, floored at zero |

An external payment ledger must reserve the refund atomically and reconcile the actual transfer. Use the return ID to prevent a retried request from paying twice.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → screen → route ── ineligible → done
                      └── inspect → resolve → reviewed
```

The return arrives on day 30, so it is still eligible. Two of three units may be returned. Wait for inspection before promising a refund. Two units at the discounted 30.00 give 60.00. Prior credits leave 90.00 − 45.00 = 45.00 available. Approval therefore returns **45.00** as normalized decimal text.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
returns/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "returns"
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
  output days: Number;
  output quantity: Number;
  output remaining: Number;
  output net: Number;
  output paid: Number;
  output credited: Number;
}

decision_task screen {
  input days: Number;
  input quantity: Number;
  input remaining: Number;
  input net: Number;
  input paid: Number;
  input credited: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input age: Number = days;
    input units: Number = quantity;
    input left: Number = remaining;
    output choice: String;
    rule age > 30 -> "expired";
    rule units > left or units <= 0 -> "quantity";
    default "inspect";
  }
}

xor_split route {}
input_request review {
  prompt "Inspection passed?";
  output approved: Bool;
}

decision_task resolve {
  input days: Number;
  input quantity: Number;
  input remaining: Number;
  input net: Number;
  input paid: Number;
  input credited: Number;
  input approved: Bool;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input passed: Bool = approved;
    input refund: Number = min([quantity * net, max([0, paid - credited])]);
    output choice: String;
    rule passed -> string(refund);
    default "decline";
  }
}

end_event done { input result: String; }

process run {
  flow start -> screen;
  flow screen -> route;
  flow route -> review when screen.result == "inspect";
  flow route -> done else;
  flow review -> resolve;
  flow resolve -> reviewed;

  bind start.days -> screen.days;
  bind start.quantity -> screen.quantity;
  bind start.remaining -> screen.remaining;
  bind start.net -> screen.net;
  bind start.paid -> screen.paid;
  bind start.credited -> screen.credited;
  bind screen.result -> done.result;
  bind start.days -> resolve.days;
  bind start.quantity -> resolve.quantity;
  bind start.remaining -> resolve.remaining;
  bind start.net -> resolve.net;
  bind start.paid -> resolve.paid;
  bind start.credited -> resolve.credited;
  bind review.approved -> resolve.approved;
  bind resolve.result -> reviewed.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/returns-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"45"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Inspection passed?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Inspection passed?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"45"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"45"},"replies":[{"prompt":"Inspection passed?","body":{"approved":true}}],"result":"45"},
    {"input":{"days":"31","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"45"},"result":"expired"},
    {"input":{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"45"},"replies":[{"prompt":"Inspection passed?","body":{"approved":false}}],"result":"decline"},
    {"input":{"days":"30","quantity":"2","remaining":"1","net":"30","paid":"90","credited":"45"},"result":"quantity"},
    {"input":{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"0"},"replies":[{"prompt":"Inspection passed?","body":{"approved":true}}],"result":"60"},
    {"input":{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"90"},"replies":[{"prompt":"Inspection passed?","body":{"approved":true}}],"result":"0"},
    {"input":{"days":"30","quantity":false,"remaining":"3","net":"30","paid":"90","credited":"45"},"invalid":true}
  ],
  "exercise": {"from":"age > 30","to":"age > 14","input":{"days":"30","quantity":"2","remaining":"3","net":"30","paid":"90","credited":"45"},"result":"expired"}
}
```

## Change the rule

Shorten the return window to 14 days. Verify the day 30 case now ends before inspection. Then try days 14 and 15. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If the amount differs from the unit price times quantity, inspect the refund ledger and use the price after discounts. Check that monetary credits have not also been deducted as returned units.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
