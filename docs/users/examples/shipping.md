# Shipping rate calculator

Quote a single parcel. A bulky package can cost more than its scale weight suggests. This calculator returns each charge so a support agent can explain the price.

## Policy and inputs

Use centimetres and kilograms. The carrier bills the greater of actual and dimensional weight, rounded up to a whole kilogram. Zero or negative measurements are invalid. The maximum billable weight is 30 kg. Reject unrecognised zones as unsupported.

| Destination | Standard base | Express base |
| --- | ---: | ---: |
| local | 5.00 | 8.00 |
| national | 10.00 | 14.00 |

All prices are in AUD. Add 1.50 per billable kg and a 2.00 remote surcharge where applicable. Keep arithmetic decimal until the final display. Format prices to two places in your client.

These rules and records are fictional. Use the policy owner’s approved rules before deploying.

## Trace the first case

```text
measurements → weight ─┐
zone + express → tariff ├→ answer → done
remote → surcharge ────┘
```

Multiply 40 × 30 × 25 to obtain 30,000 cm³. Divide by the carrier's 5,000 cm³/kg divisor to get 6 kg. The scale says 4.2 kg, so the billed weight is 6 kg. Freight is 6 × 1.50 = 9.00. Add 5.00 local standard and 2.00 for a remote address to get **16.00**.

The process binds the dimensions and service flags to one decision. Its named nodes feed the final table. Inspect `status` before displaying amounts. Invalid and unsupported quotes leave the charge fields blank. A separate address service assigns the zone and remote flag.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
shipping/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "shipping"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

Quote = {status: String, kg: String, base: String, freight: String, fee: String, total: String};

start_event start {
  output kg: Number;
  output lengthCm: Number;
  output widthCm: Number;
  output heightCm: Number;
  output zone: String;
  output express: Bool;
  output remote: Bool;
}

decision_task calculate {
  input kg: Number;
  input lengthCm: Number;
  input widthCm: Number;
  input heightCm: Number;
  input zone: String;
  input express: Bool;
  input remote: Bool;
  output result: Quote = answer;
  decision_table tariff {
    output result: Number;
    policy FIRST;
    input area: String = zone;
    input fast: Bool = express;
    output choice: Number;
    rule area == "local" and fast -> 8;
    rule area == "local" -> 5;
    rule area == "national" and fast -> 14;
    rule area == "national" -> 10;
    default 0;
  }
  decision_table surcharge {
    output result: Number;
    policy FIRST;
    input outlying: Bool = remote;
    output choice: Number;
    rule outlying -> 2;
    default 0;
  }
  context weight {
    output result: Number;
    entry volume: Number = lengthCm * widthCm * heightCm / 5000;
    result ceiling(max([kg, volume]), 0);
  }
  decision_table answer {
    output result: Quote;
    policy FIRST;
    input smallest: Number = min([kg, lengthCm, widthCm, heightCm]);
    input charge: Number = tariff.result;
    input mass: Number = weight.result;
    input extra: Number = surcharge.result;
    output choice: Quote;
    rule smallest <= 0 -> {status: "invalid", kg: "", base: "", freight: "", fee: "", total: ""};
    rule charge == 0 or mass > 30 -> {status: "unsupported", kg: "", base: "", freight: "", fee: "", total: ""};
    default {status: "quoted", kg: string(mass), base: string(charge),
      freight: string(mass * 1.5), fee: string(extra),
      total: string(charge + mass * 1.5 + extra)};
  }
}

end_event done { input result: Quote; }

process run {
  flow start -> calculate;
  flow calculate -> done;

  bind start.kg -> calculate.kg;
  bind start.lengthCm -> calculate.lengthCm;
  bind start.widthCm -> calculate.widthCm;
  bind start.heightCm -> calculate.heightCm;
  bind start.zone -> calculate.zone;
  bind start.express -> calculate.express;
  bind start.remote -> calculate.remote;
  bind calculate.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/shipping-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `completed`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"kg":"4.2","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":{"status":"quoted","kg":"6","base":"5","freight":"9","fee":"2","total":"16"}}
```

## Check your results

Start a fresh instance for each case. Send only its `input` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"kg":"4.2","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"quoted","kg":"6","base":"5","freight":"9","fee":"2","total":"16"}},
    {"input":{"kg":"6","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"quoted","kg":"6","base":"5","freight":"9","fee":"2","total":"16"}},
    {"input":{"kg":"6.01","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"quoted","kg":"7","base":"5","freight":"10.5","fee":"2","total":"17.5"}},
    {"input":{"kg":"4.2","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"national","express":true,"remote":false},"result":{"status":"quoted","kg":"6","base":"14","freight":"9","fee":"0","total":"23"}},
    {"input":{"kg":"30","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"quoted","kg":"30","base":"5","freight":"45","fee":"2","total":"52"}},
    {"input":{"kg":"4.2","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"island","express":false,"remote":true},"result":{"status":"unsupported","kg":"","base":"","freight":"","fee":"","total":""}},
    {"input":{"kg":"30.01","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"unsupported","kg":"","base":"","freight":"","fee":"","total":""}},
    {"input":{"kg":"4.2","lengthCm":"40","widthCm":"0","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"invalid","kg":"","base":"","freight":"","fee":"","total":""}},
    {"input":{"kg":true,"lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"invalid":true}
  ],
  "exercise": {"from":"outlying -> 2","to":"outlying -> 3","input":{"kg":"4.2","lengthCm":"40","widthCm":"30","heightCm":"25","zone":"local","express":false,"remote":true},"result":{"status":"quoted","kg":"6","base":"5","freight":"9","fee":"3","total":"17"}}
}
```

## Change the rule

Increase the remote surcharge to 3.00. Only the surcharge and total change. Repeat the national express case to confirm that a non-remote parcel is unaffected. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

A surprising weight often means the dimensions arrived in millimetres. Convert each dimension before multiplying. A one-gram excess above a whole kilogram also moves the quote to the next kilogram.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)

For rates maintained by another system, [request a quote from a carrier](../http.md).
