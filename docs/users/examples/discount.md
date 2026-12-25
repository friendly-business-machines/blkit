# Customer discount eligibility

Choose one customer discount for a mixed basket. Return the winning offer, qualifying amount and final price so a customer can understand why the code they entered did or did not win.

## Policy and inputs

Use the merchandise value before discounts and the subset excluded by the product catalogue. Validate that the excluded amount lies between zero and the basket total. Verify membership and coupon validity in your application. Use AUD for all four amounts.

| Offer | Eligibility | Value |
| --- | --- | --- |
| Member | Active and at least 100.00 eligible | 10% rounded to cents, capped at 15.00 |
| Coupon | Valid and at least 8.00 eligible | 8.00 |
| Neither | No positive offer | 0.00 |

Never stack the offers. Prefer the larger amount. A positive tie goes to the member. Under the initial rates the smallest member saving is 10.00, so use the exercise to create a tie.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
goods − excluded → loyalty ─┐
                 → voucher ─┴→ winner → answer → done
```

Of 140.00 in the basket, 20.00 is excluded. The qualifying subtotal is 120.00. The member receives 12.00 and the coupon offers 8.00. Pick 12.00 once, then subtract it from the full 140.00 to leave **128.00**. The named Offer record carries the selected reason alongside the amounts.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
discount/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "discount"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

Offer = {reason: String, eligible: String, saving: String, due: String};

start_event start {
  output goods: Number;
  output excluded: Number;
  output member: Bool;
  output coupon: Bool;
}

decision_task calculate {
  input goods: Number;
  input excluded: Number;
  input member: Bool;
  input coupon: Bool;
  output result: Offer = answer;
  decision_table loyalty {
    output result: Number;
    policy FIRST;
    input isMember: Bool = member;
    input subtotal: Number = goods - excluded;
    output choice: Number;
    rule isMember and subtotal >= 100 -> min([15, round(subtotal * 0.1, 2)]);
    default 0;
  }
  decision_table voucher {
    output result: Number;
    policy FIRST;
    input valid: Bool = coupon;
    input spend: Number = goods - excluded;
    output choice: Number;
    rule valid and spend >= 8 -> 8;
    default 0;
  }
  decision_table winner {
    output result: String;
    policy FIRST;
    input loyal: Number = loyalty.result;
    input promo: Number = voucher.result;
    output choice: String;
    rule loyal == 0 and promo == 0 -> "no qualifying offer";
    rule loyal >= promo -> "member";
    default "coupon";
  }
  context answer {
    output result: Offer;
    entry best: Number = max([loyalty.result, voucher.result]);
    result {reason: winner.result, eligible: string(goods - excluded),
      saving: string(best), due: string(goods - best)};
  }
}

end_event done { input result: Offer; }

process run {
  flow start -> calculate;
  flow calculate -> done;

  bind start.goods -> calculate.goods;
  bind start.excluded -> calculate.excluded;
  bind start.member -> calculate.member;
  bind start.coupon -> calculate.coupon;
  bind calculate.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/discount-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `completed`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"goods":"140","excluded":"20","member":true,"coupon":true}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":{"reason":"member","eligible":"120","saving":"12","due":"128"}}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"goods":"140","excluded":"20","member":true,"coupon":true},"result":{"reason":"member","eligible":"120","saving":"12","due":"128"}},
    {"input":{"goods":"120","excluded":"20","member":true,"coupon":true},"result":{"reason":"member","eligible":"100","saving":"10","due":"110"}},
    {"input":{"goods":"119.99","excluded":"20","member":true,"coupon":true},"result":{"reason":"coupon","eligible":"99.99","saving":"8","due":"111.99"}},
    {"input":{"goods":"220","excluded":"20","member":true,"coupon":true},"result":{"reason":"member","eligible":"200","saving":"15","due":"205"}},
    {"input":{"goods":"140","excluded":"20","member":false,"coupon":false},"result":{"reason":"no qualifying offer","eligible":"120","saving":"0","due":"140"}},
    {"input":{"goods":"119","excluded":"20","member":true,"coupon":false},"result":{"reason":"no qualifying offer","eligible":"99","saving":"0","due":"119"}},
    {"input":{"goods":"140","excluded":"20","member":"yes","coupon":true},"invalid":true}
  ],
  "exercise": {"from":"subtotal * 0.1","to":"subtotal * 0.08","input":{"goods":"120","excluded":"20","member":true,"coupon":true},"result":{"reason":"member","eligible":"100","saving":"8","due":"112"}}
}
```

## Change the rule

Reduce the member rate to 8%. At exactly 100.00 qualifying spend both offers now return 8.00. Check the reason as well as the amount to verify the tie rule. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If exclusions appear twice, check which total you used for the final subtraction. Eligibility uses the reduced subtotal. Payment is based on the full basket less one saving.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
