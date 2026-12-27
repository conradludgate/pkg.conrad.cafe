# Local AppView

Run `cargo run --locked -- appview.redb` from the repository root. One process
owns the redb file and runs discovery, four workers and a Hyper HTTP/1 service
with matchit routes. Set `PKG_PORT` to change the default loopback port of 8787.
The API is for trusted local users. Keep it off public networks.

The [Pantry overlay design](./overlays.md) describes a separate deployment
model for private Spaces and upstream queries. This server has no Space
authentication, tenant isolation or dependency firewall.

## Discovery sources

By default the AppView connects to Bluesky US East over XRPC. Set
`PKG_JETSTREAM_URLS` to replace that default with one or more comma-separated
WebSocket URLs. For example, to run Bluesky and Microcosm concurrently, use

```sh
export PKG_JETSTREAM_URLS='wss://jetstream.us-east.bsky.network/xrpc/network.bsky.jetstream.subscribeEvents,wss://jetstream2.fr.hose.cam/subscribe'
cargo run --locked -- appview.redb
```

Each URL must use `wss` without credentials, query parameters or fragments.
The path selects the protocol. Each listener reconnects independently and
resumes from its own persisted cursor, keyed by URL. Reordering the list
preserves checkpoints. A new URL starts at the live tail.

- [XRPC](https://bsky.network/docs/jetstream/) uses
  `/xrpc/network.bsky.jetstream.subscribeEvents` and sequence numbers.
- [Legacy](https://github.com/bluesky-social/jetstream-legacy) uses
  `/subscribe` and Unix microseconds. Legacy streams also deliver account
  and identity events even with collection filters. The AppView ignores them.

## Inspect the queue

```sh
base=http://127.0.0.1:8787
curl "$base/status"
curl "$base/jobs"
curl "$base/records"
uri=at://did:web:example.org/cafe.conrad.pkg.package/foo
curl -G --data-urlencode "uri=$uri" "$base/record"
curl -X POST -H 'X-Pkg-Retry: 1' --url-query "uri=$uri" "$base/jobs/retry"
```

- `/status` lists each configured URL, API and last queued cursor in `sources`.
  The top-level `cursor` mirrors the first source. A null cursor means no
  matching discovery has been queued. Cursors alone cannot show connectivity.
- `/jobs` lists pending, running and dead refreshes. For pending jobs, `due` is
  the earliest retry time. For running jobs it is the lease expiry. Times are
  Unix seconds. Retry accepts only dead jobs and resets the attempt budget.
- `/records` lists URIs with completed observations, including tombstones. Both
  lists return up to 100 entries in URI order. Pass the last URI as the
  URL-encoded `after` parameter for the next page.
- `/record` returns 404 until the first successful refresh. A null
  `observation.record` indicates absence. Check `verified` to distinguish
  signed observations from older entries without repository proofs. A failed
  refresh leaves the previous observation visible with `refreshOutstanding`
  set, even after retries stop.

## Follow record relationships

`GET /record?uri=…` includes outgoing `links` for verified records. Each link
has a `kind` and a `target`. Builds pin releases by CID. Audits and trust
records pin criteria the same way. Releases follow the current package by URI.

Use the link's `target` as `uri` and include its `cid` when present. For example,
given a build URI, these commands fetch the exact release and list records
pointing to that version. They require `jq`.

```sh
build=at://did:web:example.org/cafe.conrad.pkg.build/3jui7kd2z2y2e
link=$(curl -fsSG --data-urlencode "uri=$build" "$base/record" |
  jq -ce '.links[] | select(.kind == "release")')
release=$(echo "$link" | jq -r .target)
cid=$(echo "$link" | jq -r .cid)
curl -G --data-urlencode "uri=$release" --data-urlencode "cid=$cid" "$base/record"
curl -G --data-urlencode "target=$release" --data-urlencode "cid=$cid" "$base/references"
```

- `resolution` is `current` or `historical` when the verified version is
  available locally, `unresolved` when it is missing, or `wrongCollection`
  when the target has the wrong record type. The AppView resolves links
  at read time, including links from historical records.
- An exact lookup returns the latest verified observation of that URI and
  CID, even after a later edit or deletion. Check `current` before using it
  as current state. An unknown pair returns 404. No lookup schedules a fetch.
- `/references` returns up to 100 distinct current verified source records
  ordered by URI. Pass the last source URI as `after` for the next page.
  Omit `cid` to find every reference to the target across versions. A source
  can mention an unresolved target. A reference alone confers no authority.
- Dependencies, audit subjects and trust subjects are indexed by their exact
  package strings or auditor DIDs. No version range matching, PURL
  normalization or trust evaluation is performed.

The first startup with an existing database builds missing indexes from local
history. Refreshes update the indexes and the observation in one transaction.

## Check direct grants for an audit

`GET /trust` takes an audit `uri`, its exact `cid` and one or more `root`
DIDs chosen by the caller. For example, use the URI and CID of an audit
returned by `/references` and repeat `root` for each independent trust root.

```sh
curl -G "$base/trust" --data-urlencode "uri=$audit" --data-urlencode "cid=$cid" \
  --data-urlencode 'root=did:web:alice.example' \
  --data-urlencode 'root=did:web:bob.example'
```

An unknown audit version returns 404. The report identifies the auditor by
the DID of the signed audit repository. Each distinct criterion URI and CID
in the audit receives one result from the same local database snapshot.

| Status | Meaning |
| --- | --- |
| `matched` | One root's current verified trust record names the auditor and pins this criterion. `grant` gives that record's URI and CID. |
| `noDirectGrant` | No matching grant was found in the local index. Trust is never followed transitively. |
| `grantPending` | Only grants with outstanding refreshes matched. |
| `auditPending` | The current audit has an outstanding refresh. |
| `historicalAudit` | The requested audit version is no longer current. |
| `invalidCriterion` | The reference does not identify a criterion record by DID. |
| `unresolvedCriterion` | The exact criterion version has no verified local observation. |

An older verified criterion version can still match its exact pin. An edit
or signed removal of a grant stops it matching as soon as the observation
commits. Other roots can still supply a grant. Full audits, deltas and
violations use the same grant check.

This report only answers who granted which authority in the local snapshot.
An empty criteria list supplies no evidence. The caller must still check its
required criteria, scope, subject, feed freshness and applicable violations.
A match cannot approve a release or recipe, and a missing audit cannot clear
a known violation. See the [evaluation policy](./evaluation-policy.md).

## Check audit coverage

Use `GET /coverage` for one pinned release or build and one required
criterion. Supply the roots authorized for that particular kind of review.
For instance, given the URI and CID of a release and a criterion, run

```sh
curl -G "$base/coverage" \
  --data-urlencode "uri=$release" --data-urlencode "cid=$release_cid" \
  --data-urlencode "criterion=$criterion" --data-urlencode "criterionCid=$criterion_cid" \
  --data-urlencode 'root=did:web:alice.example'
```

Repeat `root` to accept direct grants from multiple roots. For a recipe, pass
the build URI and CID and the roots and criterion for recipe review. A client
that needs both subjects must check them separately. The server reads one
local snapshot per request and returns 404 for an unknown subject pin.

| Status | Local evidence |
| --- | --- |
| `blocked` | An authorized violation applies, or the selected publisher has conflicting source digest claims for the release PURL. |
| `insufficientEvidence` | A required binding, criterion or current authorized review is missing, the subject refresh is outstanding, or a relevant range cannot be interpreted. |
| `covered` | At least one current directly authorized review matches, with no known block or gap in these checks. |

Inspect `reviews`, `blocks` and `gaps` for the evidence and reasons. A known
block takes precedence over positive reviews. The server retains negative
findings after audit edits and deletions because disappearance alone does
not establish withdrawal. Losing the last applicable grant removes that
auditor's authority over both reviews and violations. A pending grant refresh
cannot supply a positive review or clear a violation.

The evaluator supports these bindings.

- **Source** requires a release PURL, the publisher's package URI, and an
  archive integrity value using `sha256` and 64 lowercase hex digits. A
  `#library` audit must match the PURL and digest plus any release pin it
  supplies. A package-only `#full` or delta cannot establish this coverage.
- **Recipe** requires a `#build` audit pinning that build URI and CID, the
  verified release it references, and supported source and external recipe
  digests. A `#buildViolation` applies only to its pinned build.
- **Identity** supports simple Cargo and native PURLs with ASCII alphanumeric
  names, hyphens and underscores, and SemVer versions without build metadata.
  The version must equal the release field. Native names and namespaces must
  match the package key and publisher DID. External registry ownership is
  outside this check.
- **Ranges** use Cargo version requirements for `#violation` records naming
  the unversioned Cargo PURL. Unsupported ranges and native range semantics
  leave applicability unknown.

Coverage describes metadata held by this AppView. It does not verify the
artifact bytes, establish feed completeness, apply maturity thresholds or
approve installation. No requests to registries or PDSs run during evaluation.

## Delivery and evidence

[Jetstream](https://bsky.network/docs/jetstream/) filters commits to the six
record collections. A single transaction advances the source cursor and
schedules a refresh by AT URI. The job and observation `seq` is a local queue
sequence, independent of every source cursor. Replays from the same source
are ignored. Different URIs at the same legacy timestamp are accepted.

A later discovery supersedes outstanding work for that URI, including an
in-flight request. Multiple sources can therefore cause extra PDS reads.
Even a delete triggers the same lookup.

A worker claims a 60-second lease, then releases the database transaction.
It [resolves the DID](https://atproto.com/specs/did) and calls
[`com.atproto.sync.getRecord`](https://github.com/bluesky-social/atproto/blob/main/lexicons/com/atproto/sync/getRecord.json)
for a partial repository archive. The worker checks the block hashes, the
commit DID and signature under the resolved `#atproto` Multikey (P-256 or
secp256k1), and the requested collection and record key in the signed tree.
A missing block, an invalid proof or an HTTP error fails the refresh. Only a
tree lookup proving absence can produce a verified tombstone.

For a present record the worker also checks the record key and validates
the value against the embedded Lexicons, including strong reference syntax.
It does not fetch the referenced records. The archive is stored alongside the
observation. The API returns the commit CID, revision and public signing key in
`observation.proof`. For each URI the queue rejects revisions older than its
last verified observation and conflicting commits at the same revision.

Resolution and retrieval share a 20-second timeout.
The worker supports did:plc and hostname-only did:web, DNS hosts with public
IPv4 addresses, HTTPS on port 443, no redirects and at most 2 MiB per response.

Completion checks the lease and atomically saves the observation, updates
the current pointer and removes the job. Expired leases become claimable on
the same schedule as queued work. Failed attempts retry after 1, 2, 4 and 8
seconds. A fifth failure or expired final lease leaves a dead job.

Observation history is local and grows without pruning. It can miss intermediate
versions due to coalescing and bounded stream replay. There is no backfill or
account reconciliation yet. `verified` describes that path in a signed
snapshot. The worker relies on the resolved DID document, does not check
PLC history or the entire repository, and cannot establish that a snapshot
is the latest head. Trust, withdrawal and maturity require separate evaluation.
