# Rust tooling

Use `fd` to locate paths, `rg` for text and `ast-grep` for Rust patterns.
Start with relevant symbols and use Serena for outlines, definitions and
references when available. Check macros, generated Rust strings and `.bl`
fixtures with `rg` as semantic references can miss them.

Use `rtk` only for optional previews. It can omit matches, hunks and
diagnostic details. Keep required verification commands unchanged.

## Rust checks

- `mise run lint` runs the same Rust lint checks as pull request CI.
  It checks formatting, then runs Clippy with warnings denied for the CLI
  in isolation and for the workspace with all targets and features enabled.
  Without mise, run
  `sh scripts/check-rust.sh`.
- `mise run lint-features` checks minimal core and the local runtime
  separately. Use it for changes to Cargo features or conditional code.
  A workspace build combines features and can hide configuration errors.
- `mise run lint-docs` builds workspace documentation and rejects broken
  intra-doc links. Use it for Rust documentation or public API changes.

The workspace opts into Clippy checks for debug macros, fallible `From`
implementations, large futures and undocumented unsafe blocks. The dev
harness allows generated fixture names, unused helpers and expression
parentheses inside its generated modules. Keep those exceptions local.

## Delivery tests

- Run heavyweight Cargo commands one at a time against the shared target.
  This includes generated consumers, rustdoc, Clippy and workspace tests.
  Leave each command's internal scheduling intact.
- Start with a failing case. For compiler changes, cover all three levels
  where applicable. Check that invalid source produces a diagnostic before
  Rust emission, compile a valid generated consumer, then execute it and
  assert the business result. Exercise literals as well as variables,
  shadowing and alternative paths when they affect the change.
- For changes spanning the compiler and runtime, compile one representative
  generated scope and one handwritten graph early, before porting all
  fixtures. Use `mise run test-fast` for source checks and
  `mise run test-generated <name>` for a selected generated consumer.
  When a batch fails, inspect its first Rust diagnostic and isolate the
  relevant consumer before counting independent defects.
- For each new persisted field, exercise a valid round trip and a valid
  value in the wrong location, such as another activation or branch.
  Verify recovery rejects incompatible data before dispatch and preserves
  committed progress. Include restart and handoff when both are affected.

## Targeted analysis

Run `mise install` to install the pinned tools. These checks are on demand.
They run separately from the standard lint pass.

- **Dependencies** — After manifest or lockfile changes, run `mise run audit`
  for RustSec advisories, bans and sources across the locked workspace.
  Check network access if the advisory database cannot refresh. Review each
  match against the versions and features in use. `mise run licenses` lists
  dependencies by licence for review. The project has no licence allowlist.
- **Features** — For changes to core features or optional dependencies, run
  `mise run check-features`. It compiles each feature individually, as well
  as minimal and all-feature builds. Keep `lint-features` for strict Clippy
  on representative combinations.
- **Coverage** — Use `mise run coverage blkit-transpiler` to identify gaps
  in one package's library unit tests. This excludes integration and
  generated-consumer tests.
- **Miri** — Run `mise run miri-setup` once to install the pinned nightly
  and prepare its sysroot. For unsafe code or suspected undefined behaviour,
  select a small, isolated library test with
  `mise run miri blkit-transpiler failed_alternative_does_not_discard_valid_branch`.
  Check that the filter matched a test.
- **Mutation testing** — Use `mise run mutants <file> [pattern]` on a
  library source file. Pass a repository-relative path and an optional
  regular expression to narrow the mutations. One worker tests a scratch
  copy with the package's library tests by default. Review survivors in
  `mutants.out/` and rerun with a relevant integration target before adding
  assertions. For example, this checks the compiler's identifier helper.

  ```sh
  mise run mutants --test language crates/blkit-transpiler/src/compiler.rs \
    'replace identifier -> bool with false$'
  ```

## Dependencies and APIs

- Filter `cargo tree` or `cargo metadata --format-version 1` to the packages
  and features in question.
- For unfamiliar public APIs, use the standalone CLI
  `rust-docs-mcp call get_item --params` with JSON specifying the crate,
  version from `Cargo.lock` and item path.
- For public API changes, run
  `cargo semver-checks -p blkit-core --baseline-rev <base> --default-features`.
  Replace `<base>` with the comparison revision and include affected features
  with `--features`.
- Treat `cargo machete --json --skip-target-dir` as advisory. Check stderr,
  crate aliases, generated code and shared test helpers before removing
  dependencies.
