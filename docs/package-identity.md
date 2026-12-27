# Package identity

`cafe.conrad.pkg` uses Package URLs (PURLs) as its canonical application-level identifiers for packages and releases. AT URIs and CIDs identify where claims are stored and which exact record version is being verified; they do not replace the PURL of the package described by a claim.

The intended separation is:

```text
PURL             package or release identity
AT URI           current location of an AT Protocol record
record CID       exact version of an AT Protocol claim
artifact digest  exact bytes described by a release or build
```

## Native PURL type

Packages created in this network use the custom PURL type `pkg.conrad.cafe`:

```text
pkg:pkg.conrad.cafe/<did-method>/<method-specific-id>/<package-name>
pkg:pkg.conrad.cafe/<did-method>/<method-specific-id>/<package-name>@<version>
```

The repeated `pkg` is intentional. The first `pkg` is the PURL scheme and `pkg.conrad.cafe` is the package type.

Within the PURL model:

```text
type       pkg.conrad.cafe
namespace  <did-method>/<method-specific-id>
name       <package-name>
version    absent for a package; required for a release
```

The namespace is a reversible representation of the publisher DID. Retaining the DID method avoids assuming that every publisher uses the same identity system.

## Supported DID methods

The initial design supports both DID methods currently supported by AT Protocol.

### did:plc

For a publisher with this DID:

```text
did:plc:ewvi7nxzyoun6zhxrhs64oiz
```

The package and release PURLs are:

```text
pkg:pkg.conrad.cafe/plc/ewvi7nxzyoun6zhxrhs64oiz/my-library
pkg:pkg.conrad.cafe/plc/ewvi7nxzyoun6zhxrhs64oiz/my-library@1.2.0
```

### did:web

For a publisher with this DID:

```text
did:web:packages.example.com
```

The package and release PURLs are:

```text
pkg:pkg.conrad.cafe/web/packages.example.com/my-library
pkg:pkg.conrad.cafe/web/packages.example.com/my-library@1.2.0
```

AT Protocol currently supports hostname-level `did:web` identities, so the initial PURL form does not need to represent path-based DID Web identifiers.

### Reconstruction

Clients reconstruct the publisher DID from the first two namespace segments:

```text
plc/ewvi7nxzyoun6zhxrhs64oiz  -> did:plc:ewvi7nxzyoun6zhxrhs64oiz
web/packages.example.com      -> did:web:packages.example.com
```

Unknown DID methods may be valid under the general PURL grammar, but clients must not accept them as supported publisher identities until both AT Protocol and this package type define their validation and canonicalization rules.

## Canonicalization

The initial canonical form has these application rules:

- the PURL type and DID method are lowercase;
- `did:plc` method-specific identifiers are lowercase;
- `did:web` hostnames are lowercase and use their normalized ASCII form;
- the namespace contains exactly the DID method and method-specific identifier before the package name;
- package PURLs omit the version;
- release PURLs include the ecosystem version exactly once in the PURL version component;
- qualifiers and subpaths are not used for native package identity in the initial model.

Package-name and version normalization will be specified alongside the first ecosystem adapter. The initial ecosystem is Cargo, with Cargo and Bazel as the first supported build systems.

## Ecosystem identities and aliases

An artifact may already have a canonical identity in another package ecosystem. For example:

```text
pkg:cargo/tokio@1.48.0
```

An AT Protocol record that makes a claim about that Cargo release should retain the Cargo PURL. Publishing a record does not grant its author ownership of the external ecosystem identity.

The proposed [crates.io adapter](./crates-io.md) pairs that PURL with the
registry's archive checksum. Registry observations have their own provenance.
Only relationships to actual AT Protocol records use AT URIs and record CIDs.

A publisher-owned native package may also expose ecosystem aliases:

```json
{
  "purl": "pkg:pkg.conrad.cafe/plc/ewvi7nxzyoun6zhxrhs64oiz/my-library@1.2.0",
  "aliases": [
    "pkg:cargo/my-library@1.2.0"
  ]
}
```

Aliases are assertions that must be verified according to application policy. They are not automatically equivalent merely because the same publisher listed them.

## Record references and proofs

PURLs identify subjects, but some relationships must also bind to exact evidence. Those objects carry both the subject PURL and an AT Protocol strong reference:

```json
{
  "release": "pkg:pkg.conrad.cafe/plc/ewvi7nxzyoun6zhxrhs64oiz/my-library@1.2.0",
  "record": {
    "uri": "at://did:plc:ewvi7nxzyoun6zhxrhs64oiz/cafe.conrad.pkg.release/3lrelease1",
    "cid": "bafyreirelease..."
  }
}
```

The PURL remains stable if the record is copied or indexed elsewhere. The strong reference proves which publisher-authored record was evaluated.

## Schema migration

Release records can carry a versioned `purl` alongside their package AT URI.
Library reviews use that identity and a digest. Builds pin release records
by strong reference. Remaining schema work includes the following steps.

- add required canonical `purl` fields to package and release records;
- use PURLs for package and release subjects throughout builds and audits;
- retain strong references where an exact record version is evidence;
- validate supported native PURL forms at the application layer;
- distinguish canonical identities from asserted aliases.

The custom `pkg.conrad.cafe` type is initially an application-defined PURL type. Its rules should be proposed to the Package URL project before relying on strict third-party PURL validators to recognize it.
