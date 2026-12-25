# Test and diagnose an instance

Start with the [first project](start.md). Keep the running server and the shell where you set `base` open. Test one change at a time so you can tell whether the error occurred during compilation, HTTP admission or execution.

## Reproduce a type error

In `main.bl`, change `end_event done { input result: Bool; }` to use `Number`. Run `blkit transpile`. The binding from `qualify.result` now sends a Boolean into a numeric input. Inspect the two port declarations and the diagnostic. Restore `Bool` and transpile again. A previously built executable keeps its old behavior until you rebuild and restart it.

## Reproduce a rejected request

```sh
url="$base/processes/guide/1/run/instances"
curl -i "$url" -H 'Content-Type: application/json' -d '{'
curl -i "$url" -H 'Content-Type: application/json' -d '{"amount":false}'
curl -i "$url" -H 'Content-Type: application/json' -d '{"amount":"99.99"}'
```

The first body is malformed JSON. The second has a Boolean in a decimal field. Both receive HTTP 400 on the local server. The third receives 202. Poll the returned ID. A completed result of `false` means the order did not qualify. Retrying the same rule with the same data will give the same decision.

In a split deployment the API can parse JSON without the compiled graph. Typed input validation occurs on the worker after admission, so inspect the stored status and error even after a successful POST.

## Handle a request for human input

When the state is `waiting-for-input`, GET the instance and inspect the prompts and response schemas. With more than one pending request, choose by prompt and confirm the schema. The following commands apply to a guide with an approval prompt and an `approved` Boolean.

```sh
instance="$base/instances/$id"
curl -fsS "$instance" | jq '.requests[] | {id,prompt,schema}'
prompt='Approve invoice exception?'
rid=$(curl -fsS "$instance" | jq -er --arg p "$prompt" '.requests[] | select(.prompt == $p) | .id')
reply="$instance/requests/$rid/response"
curl -i "$reply" -H 'Content-Type: application/json' -d '{"approved":"yes"}'
curl -i "$reply" -H 'Content-Type: application/json' -d '{"approved":true}'
curl -fsS "$instance" | jq '{status,requests,result,error}'
```

The string reply fails validation with 400 and leaves the request open.
A valid reply receives 202. Poll again for the next request or the final result.
If you lose the acknowledgement, read the instance before resubmitting. A duplicate
reply can return 409. A 404 indicates an unknown instance or request ID.

## Find the next action

| Observation | Check |
| --- | --- |
| Pending for longer than expected | Verify a worker for the exact namespace, version and process is running and has capacity. |
| Waiting for input | Inspect outstanding requests. Assign each to an authorized actor in your application. |
| A business error | Read the terminal name and follow your business recovery policy. |
| Failed | Inspect the stored error, attempts, deadlines, worker logs and last external action before retrying. |
| 503 on remote submission | Check worker registration, heartbeat and draining state, then database connectivity. |

Bound polling in automation. Store the instance ID with your business identifier. Never put sensitive payloads into a shared log. Review [deployment and recovery](operate.md) before exposing the application.
