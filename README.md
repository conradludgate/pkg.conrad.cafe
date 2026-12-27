# Pantry

Know what goes into your software.

Pantry is a decentralised package registry project built on AT Protocol.
It brings together package metadata, build recipes and independent reviews.
A recipe describes how to build software and which dependencies to resolve.
The software bill of materials (SBOM) is the ingredients list for a particular
build, recording the components, versions and digests actually used.

The [local AppView](./docs/appview.md) indexes public records and checks audit
coverage. The proposed [Spaces and AppView overlays](./docs/overlays.md) let
teams combine private records with public evidence. An organisation could use
a [dependency firewall](./docs/dependency-firewall.md) to control what its
developers and CI can discover, resolve, download and use.

## Lexicons

Pantry uses the `cafe.conrad.pkg` protocol namespace. The initial Lexicon family lives in [`lexicons/`](./lexicons):

- `cafe.conrad.pkg.package` — mutable package identity and display metadata.
- `cafe.conrad.pkg.release` — a published version and its source artifact.
- `cafe.conrad.pkg.build` — an independently published build recipe for an exact release.
- `cafe.conrad.pkg.defs` — shared definitions for artifacts and dependencies.
- `cafe.conrad.pkg.criterion` — a reusable definition of what an audit checks.
- `cafe.conrad.pkg.audit` — a signed full, delta, or violation attestation.
- `cafe.conrad.pkg.trust` — which auditor DIDs a repository accepts for criteria.
- `cafe.conrad.pkg.vetDefs` — shared package-subject and audit-kind definitions.

The AppView indexes metadata and verification state. The proposed
[artifact distribution model](./docs/artifact-distribution.md) lets independent
caches pin OCI artifacts and find peers that still have the bytes if the origin
disappears. Peers can subscribe to [digest-based moderation lists](./docs/content-moderation.md)
and enforce local sharing rules without indexing package versions.

The record shapes and example objects are documented in [`docs/lexicon-model.md`](./docs/lexicon-model.md).

The proposed [crates.io adapter](./docs/crates-io.md) indexes external releases
without creating AT Protocol records for them. It preserves the original
`.crate` bytes and compiles Cargo declarations into
[typed facts for a shared feature ruleset](./docs/cargo-dependencies.md).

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

The repository DID is the package owner and auditor identity. Package records use the package name as their record key; release, audit, and trust records use TIDs. Release records can include a canonical PURL alongside the package AT URI. Library reviews bind the PURL and archive digest. Recipe reviews pin the exact build record. Audits use AT Protocol strong references for criteria, allowing clients to verify the exact criterion record used.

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

This checks local and cross-Lexicon references and record key declarations. Run `cargo test --locked` for record validation and AppView tests.
