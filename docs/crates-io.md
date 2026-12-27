# Importing crates.io into the AppView

A client looking up `pkg:cargo/tokio@1.48.0` should be able to discover the
published archive, independent audits and alternative recipes even if Tokio's
maintainers have never used AT Protocol. The proposed adapter builds this view
from the crates.io index. It creates no PDS records, synthetic DID or signed
repository history on behalf of crates.io or the crate author.

The current [AppView](./appview.md) indexes AT Protocol records. Registry
ingestion, external subject lookup and Cargo evaluation are design proposals.

## Index first, archives on demand

Use the [registry index](https://doc.rust-lang.org/cargo/reference/registry-index.html)
as the source of release metadata. A sparse lookup can populate all versions
of one crate on demand, including when a new audit refers to an unknown PURL.
For a complete catalogue, bootstrap from the Git index and follow changes
instead of requesting every sparse index file individually. See the
[crates.io data access guidance](https://crates.io/data-access).

For each version retain the original index entry, registry identity, observation
time and available snapshot evidence, such as the Git revision. Record the
adapter version used to derive the local view. A client can compare the entry
with its own registry snapshot. Trust in an observer is a separate policy choice.

| Index input | Derived view |
| --- | --- |
| Registry, `name`, `vers` | crates.io release PURL, with registry provenance retained |
| `cksum` | SHA-256 of the original compressed `.crate` file |
| Registry download configuration | Retrieval locator for those bytes |
| `deps`, `features`, `features2`, schema version | [Cargo build facts](./cargo-dependencies.md) |
| `yanked` | Upstream selection status at this observation |

Keep alternative registries distinct even when names and versions coincide.
An AT Protocol publisher asserting the same PURL cannot replace the registry
binding. If observations of one registry release disagree on the checksum,
keep both and flag a conflict before selecting bytes. Refresh yank state
separately. A yank, stale index or unavailable download leaves historical
evidence intact. None of these events alone establishes a malware finding.

## Preserving the archive

The index is enough for discovery and preliminary feature evaluation. Fetch
the archive only for inspection, verification, use or preservation. Follow
[cache and moderation policy](./artifact-distribution.md#read-through-caches-and-peer-discovery)
and check the original bytes against `cksum`. Record successful retrieval
separately from metadata observation for [maturity](./evaluation-policy.md#how-old-is-the-release).

An OCI mirror can store the unchanged archive as one layer. Its layer digest
then matches the Cargo checksum, so a library audit and a peer's moderation
lookup still identify the same bytes. The enclosing manifest has its own digest.
Repacking the extracted tree would break that correspondence.

For inspection, bound decompression and file counts, reject paths escaping
the package root and read the published `<name>-<version>/Cargo.toml` without
executing build scripts or macros. Cargo [normalizes the published manifest](https://doc.rust-lang.org/cargo/commands/cargo-package.html).
Use it in preference to `Cargo.toml.orig`. Compare its normalized facts with
the index projection and report unresolved discrepancies. Preserve an included
lockfile as evidence without assuming it fixes downstream library resolution.

## Builds and audits

The common library subject is the release PURL plus archive algorithm and
digest. A library audit without a release pin can already describe that pair.
An audit that also specifies an AT record pin still requires that exact record.
Today's `/coverage` lookup requires a verified record URI and CID. External
lookup needs a registry-backed path with explicit provenance.

For the default Cargo recipe, derive a description from the release binding,
build system, package root and embedded manifest path. Mark it as inferred
until the archive has been checked. A recipe review must cover the relevant
build logic, including any `build.rs`. A source review alone cannot supply it.

An independent author could publish a Bazel recipe for those same bytes with
its own artifact digest and dependency facts. The current build Lexicon requires
a release strong reference. Extend it with a registry alternative carrying the
registry identity, release PURL and archive digest. An independently published
build still has its own AT URI and CID for auditors to pin.

An inferred Cargo description has no such pin. Supporting direct audits of
that description requires a stable, versioned recipe identity or an explicitly
authored build record. Until then, report missing recipe coverage. Keep the
chosen dependency graph, feature configuration and output evidence separate
from review of the recipe itself.
