# pkg.conrad.cafe

Package metadata and vetting records for AT Protocol.

## Lexicons

The initial Lexicon family lives in [`lexicons/`](./lexicons):

- `pkg.conrad.cafe.package` — mutable package identity and display metadata.
- `pkg.conrad.cafe.release` — a published version and its source artifact.
- `pkg.conrad.cafe.defs` — shared definitions for artifacts, dependencies, and build recipes.

The repository DID is the package owner. Package records use the package name as their record key; release records use TIDs. Releases reference package records by AT URI and dependencies by PURL-like strings so external ecosystems can participate.

## Validation

Run:

```sh
node scripts/validate-lexicons.mjs
```

This currently checks the repository's cross-Lexicon references and the invariants that are easy to accidentally break locally. Full Lexicon validation should be added when the implementation/runtime is selected.
