# pkg.conrad.cafe

Package metadata and vetting records for AT Protocol.

## Lexicons

The initial Lexicon family lives in [`lexicons/`](./lexicons):

- `pkg.conrad.cafe.package` — mutable package identity and display metadata.
- `pkg.conrad.cafe.release` — a published version and its source artifact.
- `pkg.conrad.cafe.defs` — shared definitions for artifacts, dependencies, and build recipes.
- `pkg.conrad.cafe.vet.criterion` — a reusable definition of what an audit checks.
- `pkg.conrad.cafe.vet.audit` — a signed full, delta, or violation attestation.
- `pkg.conrad.cafe.vet.trust` — which auditor DIDs a repository accepts for criteria.
- `pkg.conrad.cafe.vet.defs` — shared package-subject and audit-kind definitions.

The artifact distribution model is documented in [`docs/artifact-distribution.md`](./docs/artifact-distribution.md). The AppView is intended to index metadata and verification state, while OCI registries and optional content-addressed mirrors store the bytes.

The repository DID is the package owner and auditor identity. Package records use the package name as their record key; release, audit, and trust records use TIDs. Releases reference package records by AT URI and dependencies by PURL-like strings so external ecosystems can participate. Audits use AT Protocol strong references for criteria, allowing clients to verify the exact criterion record used.

## Validation

Run:

```sh
node scripts/validate-lexicons.mjs
```

This currently checks the repository's cross-Lexicon references and the invariants that are easy to accidentally break locally. Full Lexicon validation should be added when the implementation/runtime is selected.
