# Invoice processing workflow

Decide which invoices can proceed to payment. Match one supplier invoice to its purchase order and goods receipt, then ask an approver about exceptions.

## Policy and inputs

Accounts payable checks the supplier ID and invoice number against its ledger before calling this workflow. It passes the resulting `duplicate` flag, ordered quantity, received quantity, agreed unit price and invoice total in AUD. Use nonnegative quantities and a single tax basis for both amounts.

1. Stop a known duplicate even when everything else matches.
2. Send an incomplete receipt or an absolute price difference above 0.50 to a reviewer.
3. Mark an invoice within tolerance payable. A reviewer can approve or reject an exception.

The caller must reserve the invoice key transactionally and issue any payment separately.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → screen → route ── duplicate or match → done
                      └── exception → review → resolve → reviewed
```

Four units at 25.00 give an expected 100.00. All four arrived. The billed 100.51 exceeds tolerance by one cent. The screen returns `review`, the gateway opens the request and the process waits. The approval binding feeds `resolve`, which returns `payable`.

The final test with two replies sends an invalid string first. The API rejects it. Read the outstanding request again and use the same ID with the corrected Boolean.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
invoice/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "invoice"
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
  output duplicate: Bool;
  output quantity: Number;
  output received: Number;
  output price: Number;
  output billed: Number;
}

decision_task screen {
  input duplicate: Bool;
  input quantity: Number;
  input received: Number;
  input price: Number;
  input billed: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input seen: Bool = duplicate;
    input qty: Number = quantity;
    input items: Number = received;
    input delta: Number = abs(billed - quantity * price);
    output choice: String;
    rule seen -> "duplicate";
    rule qty > items or delta > 0.50 -> "review";
    default "payable";
  }
}

xor_split route {}
input_request review {
  prompt "Approve invoice exception?";
  output approved: Bool;
}

decision_task resolve {
  input duplicate: Bool;
  input quantity: Number;
  input received: Number;
  input price: Number;
  input billed: Number;
  input approved: Bool;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input yes: Bool = approved;
    output choice: String;
    rule yes -> "payable";
    default "reject";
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

  bind start.duplicate -> screen.duplicate;
  bind start.quantity -> screen.quantity;
  bind start.received -> screen.received;
  bind start.price -> screen.price;
  bind start.billed -> screen.billed;
  bind screen.result -> done.result;
  bind start.duplicate -> resolve.duplicate;
  bind start.quantity -> resolve.quantity;
  bind start.received -> resolve.received;
  bind start.price -> resolve.price;
  bind start.billed -> resolve.billed;
  bind review.approved -> resolve.approved;
  bind resolve.result -> reviewed.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/invoice-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.51"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Approve invoice exception?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Approve invoice exception?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"payable"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.51"},"replies":[{"prompt":"Approve invoice exception?","body":{"approved":true}}],"result":"payable"},
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.51"},"replies":[{"prompt":"Approve invoice exception?","body":{"approved":false}}],"result":"reject"},
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100"},"result":"payable"},
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.50"},"result":"payable"},
    {"input":{"duplicate":true,"quantity":"4","received":"4","price":"25","billed":"100.51"},"result":"duplicate"},
    {"input":{"duplicate":false,"quantity":"4","received":"3","price":"25","billed":"100"},"replies":[{"prompt":"Approve invoice exception?","body":{"approved":false}}],"result":"reject"},
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.51"},"replies":[{"prompt":"Approve invoice exception?","body":{"approved":"yes"},"invalid":true},{"prompt":"Approve invoice exception?","body":{"approved":true}}],"result":"payable"},
    {"input":{"duplicate":false,"quantity":"4","received":"4","price":false,"billed":"100.51"},"invalid":true}
  ],
  "exercise": {"from":"delta > 0.50","to":"delta > 0.51","input":{"duplicate":false,"quantity":"4","received":"4","price":"25","billed":"100.51"},"result":"payable"}
}
```

## Change the rule

Increase the tolerance to 0.51. The first invoice now passes without opening a request. An incomplete delivery still requires review. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If an exact invoice waits, compare ordered and received quantities. If a corrected reply gets 409, refresh the instance before attempting anything else. Another approver may already have answered.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
