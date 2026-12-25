# Australian personal income tax calculator

Calculate basic Australian resident income tax, showing the contribution of every marginal bracket. Compare the same taxable income across two income years without changing the answer for an existing case.

## Policy and inputs

Use the [Australian Taxation Office resident rates](https://www.ato.gov.au/tax-rates-and-codes/tax-rates-australian-residents) for **2026–27**. Set `eligible` to true only for an Australian tax resident for the entire income year who qualifies for the full tax-free threshold and uses the ordinary resident schedule. Supply annual taxable income after deductions in whole Australian dollars. This example rejects negative amounts and fractional dollars. It does not calculate taxable income from a gross salary.

| Portion of annual income | 2026–27 rate | Tax at top of band |
| --- | ---: | ---: |
| First 18,200 | 0% | 0.00 |
| Above 18,200 through 45,000 | 15% | 4,020.00 |
| Above 45,000 through 135,000 | 30% | 31,020.00 |
| Above 135,000 through 190,000 | 37% | 51,370.00 |
| Above 190,000 | 45% | Open ended |

The year is an explicit input. The scope check initially permits only 2026–27. An unsupported year or taxpayer returns a status and blank amounts. The final exercise enables a second schedule.

Use synthetic records only. The estimate excludes offsets, Medicare levy and surcharge, study loan repayments and withholding. It cannot determine your refund or balance owing.

## Trace the first case

```text
year and eligibility → scope ─────────────┐
year → lowerRate → firstBand ──────────────┤
taxable → secondBand + thirdBand + lastBand ┴→ answer → done
```

At 80,000, the first 18,200 contributes zero. The next 26,800 contributes 4,020. The remaining 35,000 contributes 10,500. Neither higher band applies. Basic tax is **14,520**. Multiplying the entire income by 30% would incorrectly charge 24,000.

Each expression caps income at the upper bound, subtracts the lower bound and floors the result at zero. The final decision combines the four amounts. The display uses normalized decimal strings. To independently check a case, start with the ATO base amount for its bracket and add the marginal rate on the excess. At 135,001 the expected total is 31,020.37.

## Run the project

Install the [CLI and prerequisites](../start.md). In an empty directory create these two files. Keep this example separate from other guides so their process names do not overlap.

```text
tax/
├── blkit.toml
└── main.bl
```

### blkit.toml

```toml
[project]
name = "tax"
blkit = "0.1.0"
build_target = "api-worker"
persistence = "local"
```

### main.bl

```bl
namespace guide;
version "1";

Assessment = {
  status: String, first: String, middle: String, upper: String, top: String, total: String
};

start_event start {
  output taxable: Number;
  output year: String;
  output eligible: Bool;
}

decision_task calculate {
  input taxable: Number;
  input year: String;
  input eligible: Bool;
  output result: Assessment = answer;
  decision_table scope {
    output result: String;
    policy FIRST;
    input amount: Number = taxable;
    input period: String = year;
    input resident: Bool = eligible;
    output choice: String;
    rule period != "2026-27" or resident == false -> "unsupported";
    rule amount < 0 or amount != floor(amount, 0) -> "invalid";
    default "estimate";
  }
  decision_table lowerRate {
    output result: Number;
    policy FIRST;
    input incomeYear: String = year;
    output rate: Number;
    rule incomeYear == "2025-26" -> 0.16;
    default 0.15;
  }
  literal_expression firstBand {
    output result: Number;
    expression max([0, min([taxable, 45000]) - 18200]) * lowerRate.result;
  }
  literal_expression secondBand {
    output result: Number;
    expression max([0, min([taxable, 135000]) - 45000]) * 0.30;
  }
  literal_expression thirdBand {
    output result: Number;
    expression max([0, min([taxable, 190000]) - 135000]) * 0.37;
  }
  literal_expression lastBand {
    output result: Number;
    expression max([0, taxable - 190000]) * 0.45;
  }
  decision_table answer {
    output result: Assessment;
    policy FIRST;
    input outcome: String = scope.result;
    input a: Number = firstBand.result;
    input b: Number = secondBand.result;
    input c: Number = thirdBand.result;
    input d: Number = lastBand.result;
    output choice: Assessment;
    rule outcome != "estimate" -> {status: outcome, first: "", middle: "", upper: "", top: "", total: ""};
    default {status: outcome, first: string(a), middle: string(b),
      upper: string(c), top: string(d), total: string(a + b + c + d)};
  }
}

end_event done { input result: Assessment; }

process run {
  flow start -> calculate;
  flow calculate -> done;

  bind start.taxable -> calculate.taxable;
  bind start.year -> calculate.year;
  bind start.eligible -> calculate.eligible;
  bind calculate.result -> done.result;
}
```

### Build and submit

Run these commands inside the project directory. Stop any other example listening on port 3000 first.

```sh
blkit transpile
cargo build --manifest-path .blkit/Cargo.toml
"${CARGO_TARGET_DIR:-.blkit/target}/debug/tax-api-worker" local.db 4 127.0.0.1:3000
```

Use a second terminal. The POST returns HTTP 202 and an instance ID. Repeat the GET until the status is `completed`.

```sh
base=http://127.0.0.1:3000
id=$(curl -fsS "$base/processes/guide/1/run/instances" \
  -H 'Content-Type: application/json' -d '{"taxable":"80000","year":"2026-27","eligible":true}' | jq -er .id)
instance="$base/instances/$id"
curl -fsS "$instance" | jq '{status,requests,result}'
```

The completed instance should contain these fields.

```text
{"status":"completed","result":{"status":"estimate","first":"4020","middle":"10500","upper":"0","top":"0","total":"14520"}}
```

The AUD 14,520 total is basic resident income tax for 2026–27 on AUD 80,000 of taxable income. It excludes offsets, the Medicare levy and surcharge, study loan repayments and withholding. This estimate cannot determine a refund or balance owing.

## Check your results

Start a fresh instance for each case. Send only its `input` object. Compare the completed `result` with the value below. An `invalid` flag means the corresponding POST should return HTTP 400. Decimal amounts use strings.

```json
{
  "cases": [
    {"input":{"taxable":"80000","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"10500","upper":"0","top":"0","total":"14520"}},
    {"input":{"taxable":"0","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"0","middle":"0","upper":"0","top":"0","total":"0"}},
    {"input":{"taxable":"18199","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"0","middle":"0","upper":"0","top":"0","total":"0"}},
    {"input":{"taxable":"18200","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"0","middle":"0","upper":"0","top":"0","total":"0"}},
    {"input":{"taxable":"18201","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"0.15","middle":"0","upper":"0","top":"0","total":"0.15"}},
    {"input":{"taxable":"44999","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4019.85","middle":"0","upper":"0","top":"0","total":"4019.85"}},
    {"input":{"taxable":"45000","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"0","upper":"0","top":"0","total":"4020"}},
    {"input":{"taxable":"45001","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"0.3","upper":"0","top":"0","total":"4020.3"}},
    {"input":{"taxable":"134999","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"26999.7","upper":"0","top":"0","total":"31019.7"}},
    {"input":{"taxable":"135000","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"27000","upper":"0","top":"0","total":"31020"}},
    {"input":{"taxable":"135001","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"27000","upper":"0.37","top":"0","total":"31020.37"}},
    {"input":{"taxable":"189999","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"27000","upper":"20349.63","top":"0","total":"51369.63"}},
    {"input":{"taxable":"190000","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"27000","upper":"20350","top":"0","total":"51370"}},
    {"input":{"taxable":"190001","year":"2026-27","eligible":true},"result":{"status":"estimate","first":"4020","middle":"27000","upper":"20350","top":"0.45","total":"51370.45"}},
    {"input":{"taxable":"80000","year":"2026-27","eligible":false},"result":{"status":"unsupported","first":"","middle":"","upper":"","top":"","total":""}},
    {"input":{"taxable":"80000","year":"2024-25","eligible":true},"result":{"status":"unsupported","first":"","middle":"","upper":"","top":"","total":""}},
    {"input":{"taxable":"-1","year":"2026-27","eligible":true},"result":{"status":"invalid","first":"","middle":"","upper":"","top":"","total":""}},
    {"input":{"taxable":"12.5","year":"2026-27","eligible":true},"result":{"status":"invalid","first":"","middle":"","upper":"","top":"","total":""}},
    {"input":{"taxable":false,"year":"2026-27","eligible":true},"invalid":true}
  ],
  "exercise": {"from":"period != \"2026-27\"","to":"period != \"2026-27\" and period != \"2025-26\"","input":{"taxable":"80000","year":"2025-26","eligible":true},"result":{"status":"estimate","first":"4288","middle":"10500","upper":"0","top":"0","total":"14788"}}
}
```

## Change the rule

Enable the 2025–26 branch in the scope check. The lowerRate table already holds that year's 16% rate from the [ATO schedule](https://www.ato.gov.au/tax-rates-and-codes/tax-rates-australian-residents). The first taxable band now contributes 4,288. Adding 10,500 gives **14,788**, a difference of 268. Retest the original year too. Stop the server, apply the exercise edit in `main.bl`, rebuild and restart. Submit the exercise input and compare it with the predicted result.

## Troubleshoot

If you get blank amounts, check the exact year string and eligibility. If the calculation differs from a tax assessment, compare the basic tax component before any offsets or levies. Recheck the official schedule before adding a year. Do not assume the previous year's bands still apply.

[Diagnose an instance](../diagnose.md) · [Browse all examples](index.md)
