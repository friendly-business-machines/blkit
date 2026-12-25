# Employee expense approval

Route an expense report for correction, manager approval and, when required, finance approval. A personal purchase appears on the report but contributes nothing to reimbursement.

## Policy and inputs

Assume one report in AUD, nonnegative receipt amounts and a separate personal line. Validate receipts and authorize the reviewer in the application. The manager and finance team must be distinct from the claimant.

| Step | Rule | If unsuccessful |
| --- | --- | --- |
| Receipt check | Ask for missing proof | Reject |
| Manager | Always required after evidence | Reject |
| Finance | Required above 250.00 eligible | Reject |
| Payroll handoff | Return the approved business amount | Reconcile any payment failure outside BLKit |

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → total → documents → missing proof? → manager
                                                ↓
                             approve ← decision → finance
                               ↓                    ↓
                             done             approve or decline
```

The report claims 180.00 lodging, 70.00 travel and 15.00 personal. The total claimed is 265.00. Only the first two amounts enter the calculation, leaving **250.00** eligible. Follow the first prompt to supply proof, then answer the manager prompt. No finance request appears at exactly 250.00.

Increase travel by one cent. The guard now sends an approved report to finance. Check `requests` after each answer. If either reviewer refuses, the only result is `rejected`. Payroll records the transfer separately.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
expense/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "expense"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

start_event start {
  output lodging: Number;
  output travel: Number;
  output personal: Number;
  output receipt: Bool;
}

decision_task total {
  input lodging: Number;
  input travel: Number;
  input personal: Number;
  input receipt: Bool;
  output result: Number = answer;
  literal_expression answer {
    output result: Number;
    expression lodging + travel;
  }
}

xor_split documents {}
input_request receiptCheck { prompt "Missing receipt supplied?"; output supplied: Bool; }
xor_split corrected {}
input_request manager { prompt "Manager approves?"; output approved: Bool; }
xor_split decision {}
input_request finance { prompt "Finance approves?"; output approved: Bool; }
xor_split checked {}

decision_task decline {
  input amount: Number;
  output result: String = answer;
  literal_expression answer {
    output result: String;
    expression "rejected";
  }
}

decision_task approve {
  input amount: Number;
  output result: String = answer;
  literal_expression answer {
    output result: String;
    expression "approved " + string(amount);
  }
}

end_event rejected { input result: String; }

end_event done { input result: String; }

process run {
  flow start -> total;
  flow total -> documents;
  flow documents -> manager when start.receipt;
  flow documents -> receiptCheck else;
  flow receiptCheck -> corrected;
  flow corrected -> manager when receiptCheck.supplied;
  flow corrected -> decline else;
  flow manager -> decision;
  flow decision -> decline when manager.approved == false;
  flow decision -> finance when manager.approved and total.result > 250;
  flow decision -> approve else;
  flow finance -> checked;
  flow checked -> approve when finance.approved;
  flow checked -> decline else;
  flow decline -> rejected;
  flow approve -> done;

  bind start.lodging -> total.lodging;
  bind start.travel -> total.travel;
  bind start.personal -> total.personal;
  bind start.receipt -> total.receipt;
  bind total.result -> decline.amount;
  bind total.result -> approve.amount;
  bind decline.result -> rejected.result;
  bind approve.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/expense-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"lodging":"180","travel":"70","personal":"15","receipt":false}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Missing receipt supplied?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Missing receipt supplied?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"supplied":true}'
curl -fsS "$instance" | jq '{status,requests,result}'

# Manager approves?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Manager approves?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"approved 250"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"lodging":"180","travel":"70","personal":"15","receipt":false},"replies":[{"prompt":"Missing receipt supplied?","body":{"supplied":true}},{"prompt":"Manager approves?","body":{"approved":true}}],"result":"approved 250"},
    {"input":{"lodging":"180","travel":"70","personal":"15","receipt":false},"replies":[{"prompt":"Missing receipt supplied?","body":{"supplied":false}}],"result":"rejected"},
    {"input":{"lodging":"180","travel":"70","personal":"15","receipt":true},"replies":[{"prompt":"Manager approves?","body":{"approved":false}}],"result":"rejected"},
    {"input":{"lodging":"180","travel":"70.01","personal":"15","receipt":true},"replies":[{"prompt":"Manager approves?","body":{"approved":true}},{"prompt":"Finance approves?","body":{"approved":true}}],"result":"approved 250.01"},
    {"input":{"lodging":"180","travel":"70.01","personal":"15","receipt":true},"replies":[{"prompt":"Manager approves?","body":{"approved":true}},{"prompt":"Finance approves?","body":{"approved":false}}],"result":"rejected"},
    {"input":{"lodging":"180","travel":"70","personal":"15","receipt":"no"},"invalid":true}
  ],
  "exercise": {"from":"total.result > 250","to":"total.result >= 250","input":{"lodging":"180","travel":"70","personal":"15","receipt":true},"replies":[{"prompt":"Manager approves?","body":{"approved":true}},{"prompt":"Finance approves?","body":{"approved":false}}],"result":"rejected"}
}
```

## Change the rule

Include exactly 250.00 in the finance review band. An approval from the manager alone can no longer authorize this report. Send a refusal from finance and confirm that no amount is approved. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If a finance prompt seems to be missing, recalculate the eligible amount excluding the personal line. Use a fresh request ID at each stage. Receipt confirmation uses the supplied field and both approval requests use approved.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
