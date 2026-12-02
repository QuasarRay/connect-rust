# CI/CD architecture

Workflows under .github/workflows/ are declarative: triggers, least-privilege
permissions, runner selection and SHA-pinned setup actions. Every executable
run step delegates to .github/scripts/Invoke-CiTask.ps1 with a named task.

## Modules

| PowerShell file | Responsibility |
| --- | --- |
| Invoke-CiTask.ps1 | Validate the task and dispatch it. |
| ci/Common.ps1 | Native command exit propagation, GitHub output, process lifecycle. |
| ci/Quality.ps1 | Cargo compilation, tests, Clippy, rustfmt, documentation and MSRV. |
| ci/Integration.ps1 | Changelog, code generation, examples, conformance and WASM. |
| ci/Delivery.ps1 | Tag-gated publishing, native binary packaging, checksums and signing. |
| ci/SelfTest.ps1 | PowerShell parser validation and workflow policy checks. |

Scripts require PowerShell 7.4 or newer. From the repository root, run:

    pwsh -NoLogo -NoProfile -File .github/scripts/Invoke-CiTask.ps1 -Task ValidateScripts
    pwsh -NoLogo -NoProfile -File .github/scripts/Invoke-CiTask.ps1 -Task ValidateWorkflows
    pwsh -NoLogo -NoProfile -File .github/scripts/Invoke-CiTask.ps1 -Task Check
    pwsh -NoLogo -NoProfile -File .github/scripts/Invoke-CiTask.ps1 -Task Test
    pwsh -NoLogo -NoProfile -File .github/scripts/Invoke-CiTask.ps1 -Task Clippy

Rust tasks need the appropriate Rust toolchain, protoc and related dependencies.

## Required CI checks

The ci.yml workflow retains the existing check, msrv-check, test, clippy, fmt,
check-changelog, check-generated-code, doc, examples, conformance (both modes),
wasm and minimal jobs. It adds workflow-contract, which parses CI PowerShell
scripts and rejects Bash, inline executable blocks and unpinned actions.

The latest-deps.yml workflow runs weekly and on demand with Cargo dependency
updates to identify compatible-version breakage without changing Cargo.lock
on main.

Use GitHub branch rulesets to require successful build, test, lint, formatting
and workflow contract jobs. A workflow cannot itself enforce branch protection.

## Publishing

The crates.io workflow runs source verification before the OIDC-enabled publish
job. Manual dispatch defaults to dry-run. A real publish requires a semantic
version tag; non-tag manual dispatch cannot publish even if dry-run is disabled.

The publish step alone receives a short-lived OIDC token or the bootstrap
CARGO_REGISTRY_TOKEN secret. Dry-run explicitly skips tier-2 crate publishing
while their workspace dependencies may not yet be indexed on crates.io; the
full workspace is still compiled, tested and linted in the preceding job.

## Binary release

Tag releases first run Cargo check, test and Clippy. Five architecture-native
runners build Linux x64 and arm64 musl, Intel and ARM macOS, and Windows x64.
The release job asserts that all five binaries exist, creates SHA256 checksums,
attests build provenance, signs with keyless cosign and publishes release
assets. Write permissions are limited to that final job.

## Security / operator tasks

- Third-party Actions use immutable Git commit SHAs.
- Checkout does not persist GitHub credentials in Git configuration.
- PR checks and build jobs have read-only GitHub permissions.
- Normal builds use Cargo.lock; latest-dependency checks deliberately update it.
- PowerShell checks every native command exit status.
- Download of changie verifies a fixed SHA256 digest.
- Release and crates.io jobs use separately configurable GitHub Environments.

**Manual actions required:** Enable GitHub Actions if disabled for the fork;
protect main and active release branches; restrict tag creation; require the
relevant status checks; configure protected crates-io and github-release
environments; configure crates.io Trusted Publishing.

Do not claim compilation, tests, packaging or sign-off are successful until
GitHub Actions has executed and reported success for the corresponding jobs.
