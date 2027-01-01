## ADDED Requirements

### Requirement: Authors can choose and test attached events

The reference and user guide SHALL explain qualified flow sources, attachment lifetimes, interrupting and non-interrupting conditions and timers, typed error filters and fallback order. Provide runnable offline examples of a condition triggered by a concurrent producer, a one-shot timer that leaves its host active and a filtered error. Explain pending sibling values, rearming, joins, reply races, durable wake-ups, retry and external effect limits, invalidated requests and compatibility with existing outcome routes.

#### Scenario: Choosing a trigger

- **WHEN** an author needs to react to a change before an activity finishes
- **THEN** the guide shows how to attach a condition and route it with `flow <activity>.<event> -> <target>;` and explains when to use a gateway, a timer or an error filter instead

#### Scenario: Reproducible examples

- **WHEN** a reader follows the documented examples
- **THEN** they can verify interruption, a continuing activity and a handled error using local execution with no live provider
