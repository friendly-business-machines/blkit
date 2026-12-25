# Model a business decision

Use the [shipping threshold project](start.md) to follow one value from the API to a decision and back. Before writing a rule, write down a pair of examples that would expose a mistake. An amount of 99.99 fails the threshold. Exactly 100 qualifies.

## Choose the inputs

Use `Number` for decimal amounts, `Bool` for a yes or no answer and `String` for text. Pick units explicitly. An amount in cents and an amount in dollars have the same type. If you need several related fields, name a record.

```bl
Order = {amount: Number, country: String, coupon: String?};
enum Service:
  standard;
  express;
```

A nullable field permits a JSON null. Include the key. Use `List<Order>` when the process needs a sequence, or `Table<Order>` for a table with declared columns. Reserve dynamic `Value` for genuinely unknown shapes. A domain name must refer to a record or enum in the same namespace and version.

## Read a process in two passes

1. Trace control. In `firstorder`, `flow start -> qualify;` schedules the decision after the start. `flow qualify -> done;` ends this route. Use an exclusive split when exactly one path continues, and a parallel split and join when both branches must finish.
2. Trace data. `bind start.amount -> qualify.amount;` passes the decimal. `bind qualify.result -> done.result;` carries the Boolean answer. A flow alone supplies no input. Ensure every route to a consumer supplies its required ports.

A decision can hide intermediate values from its callers. Name an output with `output result: Bool = free;`. The expression inside `free` computes it. Use a context for named intermediate steps and a knowledge function for reusable expressions. A knowledge function captures the task's inputs, even if a loop uses the same variable name.

## Turn a sequence of exceptions into a table

Replace the whole `literal_expression free` declaration in the first project with the following node. No changes to bindings are required.

```bl
decision_table free {
  output result: Bool;
  policy FIRST;
  input total: Number = amount;
  output eligible: Bool;
  rule total < 0 -> false;
  rule total >= 100 -> true;
  default false;
}
```

The first matching row wins. Put exclusions before general offers. Try −1, 0, 99.99 and 100. Only 100 returns true. If rows must never overlap, use `UNIQUE` and exercise the overlap cases.

## Organize a larger project

Keep `blkit.toml` at the project root. Split domain declarations, decisions and processes into named `.bl` files when they become hard to scan. Repeat the namespace and version header in each file. Transpilation finds files recursively, skips hidden directories and `target/`, and checks all discovered sources. Moving a broken example into a subdirectory will still break the build.

Commit the manifest and authored sources. Keep the generated ignore rules and lockfile under `.blkit/` so builds can use the same dependency versions. Keep local databases, uploaded documents and secrets out of version control. Regenerate Rust after each rule change. Continue with [testing and diagnosis](diagnose.md).
