# Modular PowerShell CI/CD design

Intent: preserve Connect-Rust's existing Rust CI coverage while removing Bash
and executable logic embedded in workflow YAML. All shell-level work belongs
in reviewed PowerShell 7.4+ files; setup actions remain declarative and pinned.

Constraints: preserve existing job identifiers where practical; use Cargo.lock
for normal checks; derive MSRV from Cargo.toml; keep code generation,
conformance and WebAssembly coverage. Publishing must never run from ordinary
branches, and release signing must use OIDC.

Rejected approaches: a third-party CI framework adds an interpreter, and a
single monolithic script loses modularity. Use a small dispatcher and focused
quality/integration/delivery modules with independently observable jobs.

Failure modes: malformed scripts, untrusted dependency inputs, missing host
toolchains, failed network downloads, browser startup and missing permissions.
Completion requires successful GitHub-hosted CI, not source review alone.
