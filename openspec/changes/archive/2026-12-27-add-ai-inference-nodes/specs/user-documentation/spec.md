## ADDED Requirements

### Requirement: Authors can learn inference offline
The user site SHALL show how to run inference with typed values alone and with an explicitly selected file. The examples SHALL cover typed results, a generated report, a deterministic review rule, failure paths and offline cases. Explain disclosure of bound data, the limits of structural checks, worker storage permissions and potential billing on uncertain outcomes.

#### Scenario: First run without an account
- **WHEN** a reader follows either example on a machine with the BLKit toolchain and dependencies
- **THEN** success and refusal cases run without a provider account, local model, GPU or paid service
