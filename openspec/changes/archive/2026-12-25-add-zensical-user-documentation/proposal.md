# Proposal

## Why

People delivering a BLKit application need a path from a business rule to a running, tested process. The README, language reference and small examples cover individual pieces, but readers have to assemble the project, API calls, expected decisions and deployment steps themselves.

## What Changes

- Add a Zensical site for people building, testing, deploying and operating their own BLKit projects. Link it from the README and organize navigation around delivery tasks.
- Walk through a first local project, explain typed decisions and process wiring, then show how to change a rule, diagnose failures, build a target and run it in the intended environment.
- Give each of eleven business processes a full guide with a runnable project, explicit rules, worked decisions, HTTP exchanges, expected results, edge cases and an exercise.
  - Course admission
  - Shipping rate calculator
  - SaaS subscription pricing engine
  - Invoice processing workflow
  - Employee onboarding
  - Insurance claim assessment
  - Customer discount eligibility
  - Product return and refund
  - Order fulfillment process
  - Employee expense approval
  - Australian personal income tax calculator using published resident rates for a specified income year
- Verify the rendered site and exercise the documented projects against BLKit so readers can reproduce the examples.

## Capabilities

### New Capabilities

- `user-documentation` covers the navigable user site, project delivery guides and reproducible business examples.

### Modified Capabilities

## Impact

Adds Zensical configuration and user pages, a README entry point and checks for the site and its examples. Preserves the existing reference and contributor guides. Zensical is needed to build the site only. BLKit language, generated code, runtime, HTTP contracts and project dependencies remain unchanged. Hosting and publication are separate decisions.
