# Order fulfillment process

Route a two-line order to a warehouse. A partial shipment is useful only when payment is authorized, stock exists and the buyer accepts split delivery.

## Policy and inputs

Use whole nonnegative quantities. Supply stock available to this order after other reservations. The payment service and order service supply `paid` and `split`.

1. Hold every unpaid order.
2. Backorder the whole order if no units are available.
3. If any line is short and the buyer forbids a split, hold all lines.
4. Otherwise send a pick list to the warehouse through your application and wait for dispatch confirmation.

For each line, allocate the lesser of ordered and available units. Keep the outstanding quantity against the same order line. A warehouse service owns the inventory reservation, parcel labels and idempotent dispatch.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → allocate → route ── held
                        └── dispatch request → confirm → done
```

| Item | Ordered | Available | Pick | Backorder |
| --- | ---: | ---: | ---: | ---: |
| Mugs | 3 | 2 | 2 | 1 |
| Notebooks | 2 | 2 | 2 | 0 |

The paid order permits splitting, so four units can ship. After picking, packing and carrier handoff, the warehouse confirms dispatch. The confirmation task combines that Boolean with the original quantities. Its result preserves the line totals. A negative confirmation blocks completion of dispatch and calls for investigation.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
fulfillment/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "fulfillment"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

end_event held { input result: String; }

start_event start {
  output paid: Bool;
  output split: Bool;
  output mugs: Number;
  output books: Number;
  output mugStock: Number;
  output bookStock: Number;
}

decision_task allocate {
  input paid: Bool;
  input split: Bool;
  input mugs: Number;
  input books: Number;
  input mugStock: Number;
  input bookStock: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input authorized: Bool = paid;
    input partial: Bool = split;
    input short: Bool = mugs > mugStock or books > bookStock;
    input units: Number = min([mugs, mugStock]) + min([books, bookStock]);
    output choice: String;
    rule authorized == false -> "payment hold";
    rule units == 0 -> "backorder";
    rule short and partial == false -> "hold all";
    default "pick";
  }
}

xor_split route {}
input_request dispatch { prompt "Picked, packed and dispatched?"; output sent: Bool; }

decision_task confirm {
  input sent: Bool;
  input mugs: Number;
  input books: Number;
  input mugStock: Number;
  input bookStock: Number;
  output result: String = answer;
  decision_table answer {
    output result: String;
    policy FIRST;
    input ok: Bool = sent;
    input cups: Number = min([mugs, mugStock]);
    input pads: Number = min([books, bookStock]);
    input pendingCups: Number = max([0, mugs - mugStock]);
    input pendingPads: Number = max([0, books - bookStock]);
    output choice: String;
    rule ok == false -> "dispatch blocked";
    default "shipped mugs=" + string(cups) + ", notebooks=" + string(pads) +
      " | backordered mugs=" + string(pendingCups) + ", notebooks=" + string(pendingPads);
  }
}

end_event done { input result: String; }

process run {
  flow start -> allocate;
  flow allocate -> route;
  flow route -> dispatch when allocate.result == "pick";
  flow route -> held else;
  flow dispatch -> confirm;
  flow confirm -> done;

  bind start.paid -> allocate.paid;
  bind start.split -> allocate.split;
  bind start.mugs -> allocate.mugs;
  bind start.books -> allocate.books;
  bind start.mugStock -> allocate.mugStock;
  bind start.bookStock -> allocate.bookStock;
  bind allocate.result -> held.result;
  bind dispatch.sent -> confirm.sent;
  bind start.mugs -> confirm.mugs;
  bind start.books -> confirm.books;
  bind start.mugStock -> confirm.mugStock;
  bind start.bookStock -> confirm.bookStock;
  bind confirm.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/fulfillment-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `waiting-for-input`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

### Answer the pending requests

Check the prompt and schema before replying. Each accepted reply returns 202. Repeat the GET until the next expected prompt appears or the process completes. Use the same instance ID throughout.

```sh
# Picked, packed and dispatched?
rid=$(curl -fsS "$instance" | jq -er ' .requests[] | select(.prompt == "Picked, packed and dispatched?") | .id')
curl -fsS "$instance/requests/$rid/response" -H 'Content-Type: application/json' \
  -d '{"sent":true}'
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":"shipped mugs=2, notebooks=2 | backordered mugs=1, notebooks=0"}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. For each reply, select the live request by prompt and post its `body` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"},"replies":[{"prompt":"Picked, packed and dispatched?","body":{"sent":true}}],"result":"shipped mugs=2, notebooks=2 | backordered mugs=1, notebooks=0"},
    {"input":{"paid":false,"split":true,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"},"result":"payment hold"},
    {"input":{"paid":true,"split":false,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"},"result":"hold all"},
    {"input":{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"0","bookStock":"0"},"result":"backorder"},
    {"input":{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"3","bookStock":"2"},"replies":[{"prompt":"Picked, packed and dispatched?","body":{"sent":true}}],"result":"shipped mugs=3, notebooks=2 | backordered mugs=0, notebooks=0"},
    {"input":{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"},"replies":[{"prompt":"Picked, packed and dispatched?","body":{"sent":false}}],"result":"dispatch blocked"},
    {"input":{"paid":true,"split":true,"mugs":false,"books":"2","mugStock":"2","bookStock":"2"},"invalid":true}
  ],
  "exercise": {"from":"short and partial == false","to":"short","input":{"paid":true,"split":true,"mugs":"3","books":"2","mugStock":"2","bookStock":"2"},"result":"hold all"}
}
```

## Change the rule

Suspend partial fulfillment. The original customer permits splitting, but the revised warehouse policy holds all five units until the final mug is available. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

A pick request is not a confirmed shipment. If the workflow is waiting, check the warehouse event before sending a reply. On a retry use the existing reservation and carrier reference.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
