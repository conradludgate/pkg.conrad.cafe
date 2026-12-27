# Lexicon model

The `cafe.conrad.pkg` Lexicons describe package metadata and attestations. They do not contain source code, build artifacts, consumer policy, or organization membership rules.

The repository containing a record is the author of that record. A package publisher therefore publishes package and release records from its own AT Protocol repository, while an auditor publishes audits from its own repository.

A release can carry its canonical PURL alongside its mutable package reference. Native identities use the `pkg.conrad.cafe` PURL type with a publisher namespace derived from either `did:plc` or `did:web`. See [Package identity](./package-identity.md) for the encoding and the distinction between subject identity, record location, and exact proof references.

## Lexicon family

```text
cafe.conrad.pkg.package    package identity and display metadata
cafe.conrad.pkg.release    versioned release metadata
cafe.conrad.pkg.build      independently published build recipe
cafe.conrad.pkg.defs       shared artifact and dependency objects
cafe.conrad.pkg.criterion  reusable audit criterion
cafe.conrad.pkg.audit      full, delta, and violation audits
cafe.conrad.pkg.trust      trust in another auditor DID
cafe.conrad.pkg.vetDefs    shared package-subject objects for audits
```

The namespace is intentionally flat. The audit subject variants are definitions inside `cafe.conrad.pkg.audit`, because they describe the shape of an audit rather than a general-purpose vetting namespace.

## Package records

`cafe.conrad.pkg.package` is a mutable record describing a package. Its record key is `any`; the initial application convention is to use the package name as the key.

Example:

```json
{
  "$type": "cafe.conrad.pkg.package",
  "name": "tokio",
  "displayName": "Tokio",
  "description": "An asynchronous runtime for Rust.",
  "createdAt": "2026-08-21T10:00:00.000Z"
}
```

The package record URI might be:

```text
at://did:plc:publisher/cafe.conrad.pkg.package/tokio
```

The `name` field is redundant with the record key when this convention is followed. It is retained so a record remains understandable when copied outside its repository context. Clients should treat a mismatch between the key and `name` as an application-level error.

The package record is mutable. Display names and descriptions may change without changing the identity of a release.

## Release records

`cafe.conrad.pkg.release` is a record for one published version. Release records use TIDs as record keys. A release points to the package record by AT URI, rather than by a strong reference, because the package record is mutable.

Example:

```json
{
  "$type": "cafe.conrad.pkg.release",
  "package": "at://did:plc:publisher/cafe.conrad.pkg.package/tokio",
  "purl": "pkg:cargo/tokio@1.48.0",
  "version": "1.48.0",
  "source": {
    "url": "https://registry.example/v2/publisher/tokio/blobs/sha256:abc123...",
    "integrity": {
      "algorithm": "sha256",
      "digest": "abc123..."
    }
  },
  "dependencies": [
    {
      "package": "pkg:cargo/bytes",
      "requirement": ">=1,<2"
    }
  ],
  "createdAt": "2026-08-21T10:05:00.000Z"
}
```

The source artifact is addressed by its digest, not by the registry hostname. The current Lexicon represents this as a URL plus an integrity object; the artifact-distribution design describes how that can map to OCI and optional content-addressed mirrors.

Dependencies use PURL-like strings. The Lexicon intentionally does not try to define every ecosystem's package naming or version requirement language. An ecosystem adapter interprets values such as Cargo requirements, npm ranges, Go module versions, or Maven ranges.

Build recipes are separate records. This keeps the release identity independent from build-system support and allows publisher-provided or third-party recipes to be added later without editing the release record.

## Shared package definitions

`cafe.conrad.pkg.defs` contains the objects used by releases.

### Artifact

```json
{
  "url": "https://registry.example/source.tar.zst",
  "integrity": {
    "algorithm": "sha256",
    "digest": "abc123..."
  }
}
```

### Dependency

The current pair below describes a requirement for discovery. The proposed
[Cargo dependency model](./cargo-dependencies.md) preserves conditional edges,
feature requests and aliases as facts scoped to a build definition.

```json
{
  "package": "pkg:cargo/bytes",
  "requirement": ">=1,<2"
}
```

## Build records

`cafe.conrad.pkg.build` describes one way to build an exact release. It is a separate TID-keyed record, so a package can have several recipes and recipe authors can publish them independently.

Example:

```json
{
  "$type": "cafe.conrad.pkg.build",
  "release": {
    "uri": "at://did:plc:publisher/cafe.conrad.pkg.release/3lrecipe1",
    "cid": "bafyreirelease..."
  },
  "buildSystem": "cargo",
  "root": ".",
  "recipe": {
    "url": "https://registry.example/v2/publisher/tokio-cargo/blobs/sha256:def456...",
    "integrity": {
      "algorithm": "sha256",
      "digest": "def456..."
    }
  },
  "createdAt": "2026-08-21T10:07:00.000Z"
}
```

The `release` strong reference binds the recipe to one exact release record. The `buildSystem` field is deliberately open-ended; new build systems should not require a Lexicon change merely to be named.

The proposed [external release binding](./crates-io.md#builds-and-audits)
would also allow recipes for crates.io releases that have no AT URI.

## Labels and independent assertions

Package labels can express concerns about a publisher or release. The proposed
[content moderation model](./content-moderation.md) lets a peer enforce a finding
about exact bytes using only their digest. A record CID identifies the metadata
and cannot stand in for the digest of a referenced archive.

Labels use one issuer model regardless of who publishes them. A package publisher, an organisation, a security service, or a community project can issue a label for any package, release, or build. There is no separate publisher-label versus third-party-label schema.

Conceptually, a label is an assertion from an issuer about a subject:

```text
issuer DID  ->  subject URI (and optionally CID)  ->  label value
```

For example, the following assertions may all exist for the same package:

```text
did:plc:publisher  ->  package  ->  source-git
did:web:security   ->  package  ->  vulnerability
did:web:community  ->  package  ->  category-networking
```

These should use the AT Protocol labeler model: labels are signed by the issuing labeler and distributed through its label service. A publisher that wants to label its own packages can operate a labeler identified by its own DID. Clients and AppViews select the labelers they want to consume; the label protocol does not declare a universal `authoritative` or `advisory` bit. Trust is application policy. One client may treat the publisher's `source-git` assertion as authoritative and another may treat it as merely informative.

The standard label object is intentionally small and works well for classifications and flags. VCS links and other metadata may require a structured package-specific assertion containing fields such as the forge URL, VCS type, and revision. That is a distinction in data shape, not a distinction between publisher and third-party trust. Any such assertion still has an issuer and is evaluated according to the client's trust policy.

Labels are separate from audits and trust records. A label may point a client toward a security or vetting result, but a claim such as `safeToDeploy` should continue to use the structured criterion, audit, and trust records so that clients can verify exactly what was assessed.

## Criteria

`cafe.conrad.pkg.criterion` is a record defining what an audit means. Criteria are identified by their AT URI and referenced using strong references when the exact criterion version matters.

Example:

```json
{
  "$type": "cafe.conrad.pkg.criterion",
  "name": "safeToDeploy",
  "description": "The auditor's review requirements for production deployment are satisfied.",
  "createdAt": "2026-08-21T10:10:00.000Z"
}
```

An example criterion URI is:

```text
at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy
```

The current criterion schema is intentionally descriptive. The detailed meaning belongs to the criterion author, and clients should display the criterion description rather than infer policy from its name.

## Audit records

### Library and build audit scope

Library audits and build audits are independent attestations. A library audit
assesses an exact source release against its stated criteria. It does not approve
every recipe that can build that release. A build audit assesses a particular
build definition against its stated criteria; it does not establish that the
library itself has passed a source review.

The intended audit subjects are:

- **Library:** the canonical release PURL and exact source artifact digest,
  together with the release strong reference when a release record is evidence.
- **Build:** the exact build record strong reference, binding its source release
  and recipe artifact. Build criteria must state whether their scope is the
  recipe itself or a resolved build configuration. Claims about a resolved build
  also need exact dependency inputs, features, target and relevant build
  parameters; a recipe reference alone does not identify those inputs.

An audit of a produced binary additionally needs the output artifact digest.
A build recipe audit alone does not attest to every execution or output of that
recipe.

Clients evaluate library and build coverage separately. Policy can require both
before accepting a selected build. Coverage never transfers implicitly between
the two subjects, even when the publisher or auditor is the same. Changing a
recipe does not invalidate coverage of unchanged library source, but coverage of
the old recipe does not approve the replacement. A library delta audit cannot
serve as a build delta audit.

### Exact audit subjects

An auditor publishes a `cafe.conrad.pkg.audit` record under a TID key. Its
`subject` is an open union. Each object carries its own `$type`. A full
library review binds the versioned PURL and source archive integrity. If the
review also relies on a particular release record, include its strong reference
in `release`. The following example shows the subject alone.

```json
{
  "$type": "cafe.conrad.pkg.audit#library",
  "purl": "pkg:cargo/example@1.2.3",
  "integrity": {
    "algorithm": "sha256",
    "digest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
  }
}
```

A `cafe.conrad.pkg.audit#build` subject requires a `build` strong reference.
The pinned record binds the recipe and its release reference. Use
`cafe.conrad.pkg.audit#buildViolation` with the same field for a negative
finding on that recipe. Neither statement covers the release itself.

### Package audit subjects

The package-oriented variants below describe a full review, a transition or
a violation over a version range. A `#full` subject has no required archive
binding. Free-form metadata cannot substitute for `#library` integrity.

### Full audit

```json
{
  "$type": "cafe.conrad.pkg.audit",
  "subject": {
    "$type": "cafe.conrad.pkg.audit#full",
    "package": {
      "purl": "pkg:cargo/tokio@1.48.0",
      "metadata": [
        {
          "key": "checksum",
          "value": "sha256:abc123..."
        }
      ]
    }
  },
  "criteria": [
    {
      "uri": "at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy",
      "cid": "bafyreibcriterion..."
    }
  ],
  "notes": "Reviewed source, build configuration, and dependency changes.",
  "createdAt": "2026-08-21T10:15:00.000Z"
}
```

### Delta audit

A delta audit asserts that the criterion remains satisfied across a transition.

```json
{
  "$type": "cafe.conrad.pkg.audit",
  "subject": {
    "$type": "cafe.conrad.pkg.audit#delta",
    "from": {
      "purl": "pkg:cargo/tokio@1.47.0"
    },
    "to": {
      "purl": "pkg:cargo/tokio@1.48.0"
    }
  },
  "criteria": [
    {
      "uri": "at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy",
      "cid": "bafyreibcriterion..."
    }
  ],
  "createdAt": "2026-08-21T10:20:00.000Z"
}
```

Clients can use a full audit followed by a chain of delta audits to establish coverage for a later version.

### Violation

A violation describes a package and a version requirement that does not satisfy the criterion.

```json
{
  "$type": "cafe.conrad.pkg.audit",
  "subject": {
    "$type": "cafe.conrad.pkg.audit#violation",
    "package": "pkg:cargo/openssl",
    "requirement": ">=0.9,<1.0"
  },
  "criteria": [
    {
      "uri": "at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy",
      "cid": "bafyreibcriterion..."
    }
  ],
  "notes": "Versions in this range contain an unresolved security issue.",
  "createdAt": "2026-08-21T10:25:00.000Z"
}
```

The meaning of `requirement` is ecosystem-specific. The vetting evaluator must use the appropriate version parser rather than compare the string lexically.

## Trust records

`cafe.conrad.pkg.trust` is authored by the trusting repository. It says that the author accepts another auditor's attestations for one or more exact criteria.

Example:

```json
{
  "$type": "cafe.conrad.pkg.trust",
  "subject": "did:plc:auditor",
  "criteria": [
    {
      "uri": "at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy",
      "cid": "bafyreibcriterion..."
    }
  ],
  "createdAt": "2026-08-21T10:30:00.000Z"
}
```

This is a trust edge:

```text
trusting DID ──trust record──▶ auditor DID
                                  │
                                  └──audit──▶ package
```

Trust is criterion-specific. Trusting an auditor for `safeToDeploy` does not automatically mean trusting that auditor for another criterion.

Trust records express acceptance of audits, not package recommendations. Ranking
may use the public trust graph, but influence propagation must not implicitly
delegate acceptance authority. Proposed endorsements, maturation and freshness
policies are described in [Trust and release maturity](./trust-and-maturity.md).

## References and verification

There are two important kinds of reference:

### AT URI

An AT URI identifies the current record location:

```text
at://did:plc:publisher/cafe.conrad.pkg.package/tokio
```

It is appropriate when the referenced record is mutable, such as a package profile.

### Strong reference

A strong reference combines an AT URI and a CID:

```json
{
  "uri": "at://did:plc:auditor/cafe.conrad.pkg.criterion/safeToDeploy",
  "cid": "bafyreibcriterion..."
}
```

It identifies the exact record version. Criteria are strongly referenced by audits and trust records so that a later edit to a criterion does not silently change the meaning of an old attestation.

The AppView may find candidate proof graphs, but a client should authenticate the
records before relying on a vetting result. Matching a CID establishes content
identity; authorship also needs a signed repository commit, record membership
evidence, and DID signing-key verification. The portable proof format and
historical key policy still need specification. A result should identify its
policy version, evaluation time and evidence freshness alongside the proof.

## Deliberate application-level invariants

Some rules are intentionally not encoded as Lexicon constraints yet:

- a package record's `name` should match its record key;
- a release's `package` URI should point to a package record in the same publisher repository;
- PURL syntax and version requirements are ecosystem-specific;
- a delta's `from` and `to` should refer to compatible package identities;
- an audit binds to the exact criterion version reviewed; current acceptance
  depends on explicit lifecycle rules and policy, rather than silently replacing
  that version with the current record;
- a trust graph must be evaluated with cycle detection and local policy.

Keeping these as application semantics gives us room to support multiple ecosystems and evolve the protocol without making the initial Lexicons unnecessarily rigid.
