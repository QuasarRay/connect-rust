# Modular PowerShell CI/CD Implementation Plan

> For agentic workers: use the superpowers executing-plans skill.

**Goal:** Build, test, lint and release Connect-Rust using modular PowerShell.
**Architecture:** A checked dispatcher delegates tasks to specialized modules.
**Tech stack:** PowerShell 7.4+, Rust, GitHub Actions, protoc, buf, cosign.
**Spec:** docs/superpowers/specs/2026-12-02-modular-powershell-ci-design.md

## Constraints

- No inline Bash, multiline workflow run blocks, or unpinned Actions.
- Do not persist checkout credentials or grant publish tokens to PR CI.
- Use Cargo.lock for builds except deliberate latest-dependency checks.
- Preserve generated code, conformance, WASM and minimal-feature coverage.

## Tasks

- [x] Inventory workflows and scripts on the default branch.
- [x] Introduce PowerShell task dispatcher, common code, quality tasks.
- [x] Port code generation, examples, conformance and WASM tasks.
- [x] Port publishing, cross-platform packaging, checksums and signing.
- [x] Remove Bash and embedded execution from all workflow YAML.
- [x] Pin action refs, narrow permissions and checkout credentials.
- [x] Add static workflow contract and PowerShell AST syntax checks.
- [ ] Execute Rust and PowerShell jobs in Actions and resolve failures.
- [ ] Validate an actual release candidate and environment protection.
- [ ] Merge only when all required status checks succeed.

## Review focus

- Native-command failure propagation across Linux, macOS and Windows.
- GitHub Actions output file writes and dynamic manifest-version expressions.
- Generated-code comparison and version-pinned changie download.
- Conformance and browser integration external dependencies.
- Linux arm64-musl linker, Windows binary suffix and attestation asset count.
