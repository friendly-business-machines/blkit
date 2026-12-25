# SaaS subscription pricing engine

Price a subscription after a mid-month seat increase. Produce an itemized monthly charge that a customer can reconcile with their usage.

## Policy and inputs

The billing service validates the plan, effective date and usage meter before calling this process. It supplies one of two plan names, a nonnegative whole seat count, whole days remaining from 0 through 30 and nonnegative whole usage units. This model covers one increase from the included seats.

| Plan | Monthly USD | Included seats |
| --- | ---: | ---: |
| starter | 20.00 | 2 |
| team | 40.00 | 5 |

Additional seats cost 10.00 each for a 30-day month. Round the prorated seat line half up to cents. The first 1,000 usage units are included. Units 1,001–1,500 cost 0.02 each, then each further unit costs 0.01. Tax, credits and payment collection belong to the billing system.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
start → calculate
        monthly + included → seat charge
        usage → first tier + second tier
        answer → done
```

The two tables select 40.00 and five included seats. Seven seats leave two extras. Their prorated price is 2 × 10 × 15 / 30 = 10.00. Of 1,700 units, 500 fall in the first paid tier and 200 in the second. Those lines contribute 10.00 and 2.00. The returned bill totals **62.00**.

The context uses the lower and upper bounds of each tier independently. Crossing 1,500 never reprices the first 500 charged units. `calculate.result` carries all five display fields in one named record.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
subscription/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "subscription"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

Bill = {base: String, seats: String, tierOne: String, tierTwo: String, total: String};

start_event start {
  output plan: String;
  output seats: Number;
  output days: Number;
  output usage: Number;
}

decision_task calculate {
  input plan: String;
  input seats: Number;
  input days: Number;
  input usage: Number;
  output result: Bill = answer;
  decision_table monthly {
    output result: Number;
    policy FIRST;
    input product: String = plan;
    output choice: Number;
    rule product == "team" -> 40;
    default 20;
  }
  decision_table included {
    output result: Number;
    policy FIRST;
    input product: String = plan;
    output choice: Number;
    rule product == "team" -> 5;
    default 2;
  }
  context answer {
    output result: Bill;
    entry extras: Number = max([0, seats - included.result]);
    entry charge: Number = roundHalfUp(extras * 10 * days / 30, 2);
    entry low: Number = min([500, max([0, usage - 1000])]) * 0.02;
    entry high: Number = max([0, usage - 1500]) * 0.01;
    result {base: string(monthly.result), seats: string(charge),
      tierOne: string(low), tierTwo: string(high),
      total: string(monthly.result + charge + low + high)};
  }
}

end_event done { input result: Bill; }

process run {
  flow start -> calculate;
  flow calculate -> done;

  bind start.plan -> calculate.plan;
  bind start.seats -> calculate.seats;
  bind start.days -> calculate.days;
  bind start.usage -> calculate.usage;
  bind calculate.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/subscription-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `completed`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"plan":"team","seats":"7","days":"15","usage":"1700"}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":{"base":"40","seats":"10","tierOne":"10","tierTwo":"2","total":"62"}}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"plan":"team","seats":"7","days":"15","usage":"1700"},"result":{"base":"40","seats":"10","tierOne":"10","tierTwo":"2","total":"62"}},
    {"input":{"plan":"team","seats":"5","days":"15","usage":"1000"},"result":{"base":"40","seats":"0","tierOne":"0","tierTwo":"0","total":"40"}},
    {"input":{"plan":"team","seats":"7","days":"15","usage":"1500"},"result":{"base":"40","seats":"10","tierOne":"10","tierTwo":"0","total":"60"}},
    {"input":{"plan":"team","seats":"7","days":"15","usage":"1501"},"result":{"base":"40","seats":"10","tierOne":"10","tierTwo":"0.01","total":"60.01"}},
    {"input":{"plan":"starter","seats":"3","days":"1","usage":"0"},"result":{"base":"20","seats":"0.33","tierOne":"0","tierTwo":"0","total":"20.33"}},
    {"input":{"plan":"team","seats":"7","days":false,"usage":"1700"},"invalid":true}
  ],
  "exercise": {"from":"extras * 10","to":"extras * 12","input":{"plan":"team","seats":"7","days":"15","usage":"1700"},"result":{"base":"40","seats":"12","tierOne":"10","tierTwo":"2","total":"64"}}
}
```

## Change the rule

Raise the price per additional seat to 12.00. For the first invoice the two half-month seats add 12.00. The usage tiers remain unchanged. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If a customer gets the starter rate unexpectedly, check the plan identifier. The tables default to starter, so validate the two allowed values before admission. Check whether an upstream meter already subtracted included usage.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
