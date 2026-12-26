# Deliver a project with BLKit

Start with a decision your business needs to make. Write its rules in a
`.bl` file, connect the decision to a process, then build a Rust application
that accepts requests over HTTP.

For example, a warehouse needs to know whether an order can ship today.
The decision compares stock with the quantity ordered. The process determines
who confirms dispatch, what happens when stock runs short, and what the
customer sees.

BLKit checks the types and connections when you transpile. Your application
still needs to supply accurate business data, enforce access controls and
[configure external services](http.md) such as a carrier.

## Build your application

1. [Run a first project](start.md) and verify the result before and after a rule change.
2. [Model your rules](model.md) with types, decisions and process bindings.
3. [Test processes](testing.md) with scripted approvals, carrier retries and expected outcomes.
4. [Diagnose an instance](diagnose.md), including human replies.
5. [Build and operate a service](operate.md) on a local machine or PostgreSQL.

## Start from a business problem

Explore [eleven runnable projects](examples/index.md). Calculate a [shipping quote](examples/shipping.md), handle an [invoice discrepancy](examples/invoice.md) or coordinate [HR and IT onboarding](examples/onboarding.md).
