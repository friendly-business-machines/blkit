# Choose a business example

Each guide includes a complete standalone project and a rule change you can test.
Install the [first project's prerequisites](../start.md) once. Use a fresh directory for
each guide, keep the API on loopback and stop the previous server before starting another.

| Business question | Techniques | Human reply |
| --- | --- | --- |
| [Course admission](admission.md) | Thresholds, capacity and exceptions | Conditional |
| [Shipping rate calculator](shipping.md) | Dimensional weight, service tables and fees | None |
| [SaaS subscription pricing engine](subscription.md) | Proration and progressive usage tiers | None |
| [Invoice processing workflow](invoice.md) | Purchase order matching and tolerance | Conditional |
| [Employee onboarding](onboarding.md) | Parallel branches and recovery | HR and IT |
| [Insurance claim assessment](claim.md) | Coverage, evidence and capped amounts | Conditional |
| [Customer discount eligibility](discount.md) | Exclusions and rule precedence | None |
| [Product return and refund](returns.md) | Inspection and prior credits | Conditional |
| [Order fulfillment process](fulfillment.md) | Partial stock and dispatch | Conditional |
| [Employee expense approval](expense.md) | Sequential approvals and escalation | Conditional |
| [Australian personal income tax calculator](tax.md) | Versioned marginal rates | None |

## Run the case matrix

Use the shell commands in the guide for a first run. Save the JSON from **Check your results** as `cases.json` next to `main.bl`. To submit the second case while the application runs locally, use the following commands.

```sh
base=http://127.0.0.1:3000
id=$(jq -c '.cases[1].input' cases.json |
  curl -fsS "$base/processes/guide/1/run/instances" \
    -H 'Content-Type: application/json' --data-binary @- | jq -er .id)
curl -fsS "$base/instances/$id" | jq '{status,requests,result}'
jq '.cases[1] | {replies,result}' cases.json
```

Keep the instance ID. Follow the [reply procedure](../diagnose.md) if a request appears. A labelled invalid input should fail on POST, so inspect the response with `curl -i` instead of extracting an ID. After the exercise, use `.exercise.input` and `.exercise.result`. Rebuild and restart before comparing the new outcome.
