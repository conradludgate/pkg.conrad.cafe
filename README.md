# cafe.conrad.pkg

Package metadata and vetting records for AT Protocol.

## Lexicons

The initial Lexicon family lives in [`lexicons/`](./lexicons):

- `cafe.conrad.pkg.package` — mutable package identity and display metadata.
- `cafe.conrad.pkg.release` — a published version and its source artifact.
- `cafe.conrad.pkg.build` — an independently published build recipe for an exact release.
- `cafe.conrad.pkg.defs` — shared definitions for artifacts and dependencies.
- `cafe.conrad.pkg.criterion` — a reusable definition of what an audit checks.
- `cafe.conrad.pkg.audit` — a signed full, delta, or violation attestation.
- `cafe.conrad.pkg.trust` — which auditor DIDs a repository accepts for criteria.
- `cafe.conrad.pkg.vetDefs` — shared package-subject and audit-kind definitions.

The artifact distribution model is documented in [`docs/artifact-distribution.md`](./docs/artifact-distribution.md). The AppView is intended to index metadata and verification state, while OCI registries and optional content-addressed mirrors store the bytes.

The record shapes and example objects are documented in [`docs/lexicon-model.md`](./docs/lexicon-model.md).

Library audits and build audits have separate subjects and coverage. Reviewing a
source release does not approve independently published build recipes, and
reviewing a build recipe does not establish a library source audit. The intended
scope and required evidence are described in the
[audit model](./docs/lexicon-model.md#library-and-build-audit-scope).

[Trust and release maturity](./docs/trust-and-maturity.md) describes the evidence
needed for separate audit, endorsement, and trust decisions, and explores
reputation ranking, release maturation, decay, and maintenance health as tunable
client policies. These proposals do not yet have complete Lexicon support.
A [worked evaluation policy](./docs/evaluation-policy.md) shows how a client
can decide whether to use a release and a separately published build recipe.

The canonical package identity and PURL namespace design is documented in [`docs/package-identity.md`](./docs/package-identity.md). Native package identities use the custom `pkg.conrad.cafe` PURL type and retain the publisher's AT Protocol DID method, including both `did:plc` and `did:web` publishers.

Labels follow the AT Protocol labeler model rather than a separate package-owned label record. Publishers can issue labels for their own packages, and independent services can issue labels for the same subjects. Clients decide which labeler DIDs they trust; publisher and third-party labels use the same issuer model.

The repository DID is the package owner and auditor identity. Package records use the package name as their record key; release, audit, and trust records use TIDs. The next schema revision will use canonical PURLs for package and release identity while retaining AT URIs and CIDs as record locations and cryptographic proof coordinates. Audits use AT Protocol strong references for criteria, allowing clients to verify the exact criterion record used.

## AppView

Run `cargo run --locked` to start the [local AppView](./docs/appview.md). It
uses Jetstream for discovery and queues direct PDS reads in an embedded redb
database. Workers check signed repository proofs and validate records against
the embedded Lexicons. Trust and maturity decisions remain separate.

## Validation

Run:

```sh
node scripts/validate-lexicons.mjs
```

This currently checks the repository's cross-Lexicon references and the invariants that are easy to accidentally break locally. Full Lexicon validation should be added when the implementation/runtime is selected.
