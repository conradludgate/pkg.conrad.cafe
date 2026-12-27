# Cargo dependencies as typed facts

The proposed [crates.io adapter](./crates-io.md) compiles each Cargo build
definition into data. One versioned, typed Datalog ruleset interprets those
facts across the registry. A different recipe for the same archive can have
different dependencies. Keep the original declarations and identify both
the importer and ruleset versions so an evaluation can be reproduced.

## A manifest and its facts

Consider this fragment of a published manifest.

```toml
[dependencies]
bytes = "1"
serde = { version = "1", optional = true }
rgb = { version = "0.8", optional = true }
png = { version = "0.17", optional = true }

[features]
default = ["png"]
png = ["dep:png", "color"]
color = ["dep:rgb"]
serde = ["dep:serde", "rgb?/serde"]
full = ["png", "serde"]
serialize-color = ["rgb/serde"]
```

The importer gives each dependency declaration a local edge ID. In this
example the aliases uniquely identify edges. In general retain the alias,
actual package name, source registry, Cargo version requirement, kind, target
condition, optional flag, requested features and default-feature flag. A
renamed dependency uses its alias in feature expressions. Preserve distinct
edges when the same alias occurs under different targets or dependency kinds.

Normalize manifest and index syntax to the same facts. For supported index
versions merge the feature members from `features` and `features2`, including
entries sharing a key. Keep unknown schema versions for inspection and report
incomplete evaluation. Never treat an unreadable declaration as dependency-free.

The following notation is illustrative. Each relation is a set of typed tuples
scoped to one package instance and build context. `Feature` names a local
feature, `Edge` identifies a dependency declaration and `ChildFeature` names a
feature requested on its target. The importer also retains declared features
with no members so it can validate requests.

```text
mandatory(Edge)                         mandatory("bytes")
implies(Feature, Feature)               implies("default", "png")
                                        implies("png", "color")
                                        implies("full", "png")
                                        implies("full", "serde")
enables(Feature, Edge)                  enables("png", "png")
                                        enables("color", "rgb")
                                        enables("serde", "serde")
forwards(Feature, Edge, ChildFeature)    forwards("serialize-color", "rgb", "serde")
weakly_forwards(Feature, Edge, ChildFeature)
                                        weakly_forwards("serde", "rgb", "serde")
```

Follow [Cargo feature syntax](https://doc.rust-lang.org/cargo/reference/features.html).
An optional dependency normally supplies a same-named feature that enables
the edge. An explicit `dep:alias` anywhere in the feature table suppresses
that implicit feature. Collect these references before generating implicit
facts. Here `color` activates the RGB dependency without exposing an implicit
`rgb` feature. Explicitly declared `png` and `serde` features remain available.

## Shared activation rules

The caller supplies requested features and whether to use this package's
defaults. The profile supplies eligible edges for the chosen target, host
and build phase. All four edges above are eligible in this example.
`configured` and `uses_defaults` come from each dependency declaration.

```text
input requested(Feature), use_defaults(), declared(Feature)
input eligible(Edge), configured(Edge, ChildFeature), uses_defaults(Edge)
derive enabled(Feature), active(Edge), request(Edge, ChildFeature)
derive request_defaults(Edge)

enabled(f)            if requested(f)
enabled("default")    if use_defaults(), declared("default")
enabled(g)            if enabled(f), implies(f, g)

active(d)             if eligible(d), mandatory(d)
active(d)             if eligible(d), enabled(f), enables(f, d)
active(d)             if eligible(d), enabled(f), forwards(f, d, _)

request(d, g)         if active(d), configured(d, g)
request(d, g)         if active(d), enabled(f), forwards(f, d, g)
request(d, g)         if active(d), enabled(f), weakly_forwards(f, d, g)
request_defaults(d)   if active(d), uses_defaults(d)
```

Commas mean conjunction. The underscore matches any value. Each satisfied
rule adds its head tuple. Only strong forwarding can activate an edge on its
own. Weak forwarding fires whenever the edge becomes active, even if the
request arrived first. Disabling defaults on one edge contributes no default
request from that edge and cannot cancel another parent's request.

Join each active edge with its declaration to emit a package requirement,
including the original Cargo constraint and the derived child requests.
For the example, the results below omit child defaults and show only explicit
forwarding.

| Root defaults | Requested | Active aliases | Forwarded |
| --- | --- | --- | --- |
| Off | None | bytes | None |
| On | None | bytes, png, rgb | None |
| Off | serde | bytes, serde | None |
| On | serde | bytes, png, rgb, serde | rgb/serde |
| Off | full | bytes, png, rgb, serde | rgb/serde |
| Off | serialize-color | bytes, rgb | rgb/serde |

With defaults and `serde`, the path `default → png → color → dep:rgb`
activates RGB. The independent `serde → rgb?/serde` rule can now request
its serialization feature. Retaining both derivations explains why turning
off defaults removes RGB in this configuration.

## Evaluation boundary

Compute the least fixed point by adding facts until no new tuple appears.
Use finite input domains and constants, type-check relations and require each
output variable to be bound by a positive input. Recursive rules can only add
facts. They cannot construct fresh values or negate a growing relation. Thus
even a feature cycle terminates. Bound work, memory and output separately.
Exhausting a budget yields an incomplete result and cannot justify acceptance.

Version selection and backtracking belong to the resolver. For a fixed
candidate graph, propagate child requests to the selected instances and
union requests only within the same Cargo feature-unification context.
Recompute affected facts when a candidate changes. A production profile
must account for resolver version, host build dependencies, proc macros,
target conditions and development dependencies. The example covers local
activation only. It neither selects versions nor executes package code.
