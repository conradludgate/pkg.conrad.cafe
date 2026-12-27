# Artifact distribution

`cafe.conrad.pkg` stores package and vetting metadata in AT Protocol records. It does not host source archives or build artifacts in the AppView.

The intended split is:

```text
AT Protocol
  package identity, releases, build metadata, audits, and trust

OCI registry or content-addressed mirror
  source archives, build recipes, and related artifacts

digest
  stable identity connecting metadata to bytes
```

## OCI as the default transport

An OCI registry can store arbitrary artifacts, not only container images. A source release can be represented by an OCI manifest with one or more blobs:

```text
tokio@1.48.0
└── source.tar.zst
```

The release metadata should identify the artifact by its digest, size, and media type. A registry locator is only a way to retrieve it:

```json
{
  "kind": "oci",
  "registry": "ghcr.io",
  "repository": "conradludgate/pkg/tokio",
  "digest": "sha256:...",
  "size": 123456,
  "mediaType": "application/vnd.cafe.conrad.pkg.source.tar+zstd"
}
```

The digest is the artifact identity. The registry must not be part of package identity, so the same artifact can be mirrored to another OCI registry.

The public metadata should use ordinary `https://` locators when it needs a retrieval URL. OCI tooling generally uses registry references such as:

```text
ghcr.io/conradludgate/pkg/tokio@sha256:...
```

`oci://` may be useful as an internal client convention, but it should not be required by the Lexicon.

## Layers and referrers

An artifact can contain multiple layers. A publisher-controlled release could bundle build-system data alongside the source:

```text
source artifact
├── source.tar.zst
├── Cargo.toml
├── BUCK
└── flake.nix
```

Each layer should have a media type that tells a client what it contains.

For independently published data, use separate OCI artifacts as referrers:

```text
                 ┌── Cargo recipe
                 │
source artifact ─┼── Bazel recipe
                 │
                 └── SBOM or provenance
```

Keep the manifest digest separate from each layer digest. The source audit
identifies the exact archive bytes, including their compression. A registry
reference by manifest digest retrieves the manifest, whose descriptors identify
the blobs. Adding a recipe layer changes the manifest while the source archive
can retain its digest.

Each referrer has its own digest and a `subject` pointing to the source manifest.
A registry can then answer the following question.

```text
What artifacts refer to sha256:SOURCE_MANIFEST?
```

This allows a third party to add a Bazel recipe, SBOM, signature, or reproducibility result without republishing the source archive. OCI 1.1 defines `subject`, `artifactType`, and the referrers API for this relationship.

The initial implementation can bundle publisher-controlled recipes as layers and add referrer support later for overlays and attestations.

## Provenance interoperability

OCI standardizes how metadata is attached to an artifact, but it does not define the meaning of provenance. The common provenance format for this system is an in-toto Statement containing a SLSA Provenance v1 predicate:

```text
OCI referrer
└── in-toto Statement
    └── SLSA Provenance v1 predicate
```

The referrer should identify the exact subject digest. The provenance can then describe the source revision, build entry point, builder identity, parameters, and materials used to produce that digest.

Signing and identity are separate layers. Cosign with Sigstore keyless signing, DSSE-wrapped in-toto attestations, GitHub Artifact Attestations, and GitLab/Cosign SLSA statements are all possible representations. The AppView should support a small set of known combinations rather than assume that every registry uses one envelope or signing service.

Registry support is also a capability, not an assumption. OCI Distribution 1.1 defines `GET /v2/<name>/referrers/<digest>`, but registries may not expose the API or may only partially support OCI 1.1 associations. The AppView should detect this and distinguish:

```text
verified
  a supported provenance statement and signature were verified

present-but-unrecognized
  an attached artifact exists, but its envelope or predicate is unsupported

not-found
  no usable provenance was discovered

referrers-unavailable
  the registry does not expose referrer discovery
```

The AppView is only a consumer of this evidence. It does not host the OCI registry, authorize uploads, or participate in trusted-publishing authentication. Publishers configure trusted publishing independently with their chosen registry and CI provider. The AppView resolves the release or build's registry reference, discovers attached evidence where possible, verifies it, and indexes the result.

The digest remains authoritative throughout. A registry URL, tag, provenance label, or publisher claim must never replace verification that the retrieved artifact and attestation subject match the declared digest.

## Read-through caches and peer discovery

The proposed cache runs independently of the [AppView](./appview.md). A package
client resolves a release or recipe to an expected digest using authenticated
metadata. From there the cache can serve arbitrary content by digest. A peer
needs no package index, publisher account or knowledge of version ranges.
The current AppView implements metadata lookup and audit coverage only.

1. Check [local moderation policy](./content-moderation.md) before fetching.
   Look for a verified local copy under the algorithm and digest.
2. On a miss, try the publisher's locator, configured mirrors or peers advertising
   the digest. A stale advertisement or a missing origin can be skipped.
3. Stage bytes privately with a size limit. Verify the expected digest and any
   declared size before making the object available. Discard mismatches and try
   another provider. Never replace the expected digest with one supplied by a peer.
4. Recheck policy before committing the download, advertising or serving it.
   The receiving client independently verifies the bytes against its original pin.

An initial implementation could expose HTTP reads by digest and use configured
mirrors. Independent providers could later publish expiring advertisements
containing a digest, retrieval endpoint and expiry through an AT Protocol index
or a distributed hash table. These are discovery hints. They confer no audit
authority and need no change to the publisher's release record. Peers can keep
private caches without announcing their inventories.

### Surviving origin deletion

Ordinary cache entries can be evicted. A pin exempts a verified object from
routine eviction while local policy allows retention. Developers could pin
lockfile dependencies, auditors could retain reviewed bytes, and community
mirrors could proactively fetch selected releases before the first client read.
Independent copies protect against loss of any one host. Discovery cannot
recover bytes that no reachable provider kept.

For example, if a registry deletes a release after two peers pin its source
archive, a client with the release digest can still retrieve and verify that
archive. Reproducing the OCI bundle also requires the original manifest bytes,
configuration and all referenced layers. Preserve any required referrers and
their blobs separately. Report which objects remain available. A source pin
alone makes no promise about the recipe, provenance or complete bundle.

An origin deletion, a package withdrawal and a local distribution block have
different effects. Retaining bytes never grants permission to serve them or
establishes that a client should install them.

## Optional content-addressed mirrors

IPFS is a possible additional locator:

```text
ipfs://bafy...
```

The IPFS CID is content-addressed, so it can identify the same bytes as the OCI digest. However, a CID alone does not guarantee availability. The content must be pinned by the publisher, a pinning service, or another reachable node.

Therefore IPFS should initially be treated as an optional mirror, not the sole storage mechanism:

```json
{
  "digest": "sha256:...",
  "locators": [
    "https://registry.example/...",
    "ipfs://bafy..."
  ]
}
```

Every retrieved locator must produce bytes matching the declared digest.

## Lazy AppView ingestion

The AppView should not download every artifact, and it may not need to fully verify every record immediately.

The low-cost ingestion path is:

```text
filtered Jetstream
        ↓
durable refresh queue keyed by AT URI
        ↓
direct PDS proof, record validation and metadata index
        ↓
on-demand artifact and attestation verification
```

The [AppView](./appview.md) uses Jetstream only for discovery. A worker resolves the publisher and requests a signed repository proof from its PDS. The index stores the proof and observation, including the record CID when present. Artifact and attestation verification can be deferred until any of the following applies.

- a client requests it;
- it participates in a vetting proof;
- it is referenced by another record;
- a publisher enters an actively monitored set.

Jetstream observations must not automatically satisfy a trust decision. Vetting proofs should use records that have been validated against the authoritative repository state.

This creates two useful statuses:

```text
observed
  seen on the filtered event stream

verified
  checked against the repository and Lexicon rules
```

Audit and trust records should be verified before they contribute to `checkVetting`.
The AppView should retain the authenticated evidence used in decisions and its
verified observation history. Metadata observation and successful retrieval of
digest-matching artifact bytes are different events; lazy ingestion must not
present the former as proof of artifact exposure. Author-provided timestamps
must remain distinct from these observations.

Historical authenticity does not establish current acceptance. Withdrawal,
revocation, and supersession need explicit lifecycle semantics, and ingestion
gaps require freshness reporting and resynchronization. Retention and portable
proof formats still need specification. See
[Trust and release maturity](./trust-and-maturity.md#authenticated-time-and-history)
for the evidence requirements and the boundary between local observation policy
and possible portable witness receipts.

## Design principle

The AppView is a metadata and verification index, not a package CDN:

```text
AppView:
  What is this package?
  Which release and digest does it identify?
  Which build recipes exist?
  Who has audited it?
  Can I verify the proof?

Registry or mirror:
  Give me the bytes for this digest.
```
