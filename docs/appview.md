# Local AppView

Run `cargo run --locked -- appview.redb` from the repository root. One process
owns the redb file and runs discovery, four workers and a Hyper HTTP/1 service
with matchit routes. Set `PKG_PORT` to change the default loopback port of 8787.
The API is for trusted local users. Keep it off public networks.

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
  `observation.record` represents an explicit PDS `RecordNotFound`. A failed
  refresh leaves the previous observation visible with `refreshOutstanding`
  set, even after retries stop.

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
[`com.atproto.repo.getRecord`](https://github.com/bluesky-social/atproto/blob/main/lexicons/com/atproto/repo/getRecord.json)
without specifying a CID. This reads the current record, which may have
changed since discovery. Resolution and retrieval share a 20-second timeout.
The worker supports did:plc and hostname-only did:web, DNS hosts with public
IPv4 addresses, HTTPS on port 443, no redirects and at most 2 MiB per response.

Completion checks the lease and atomically saves the observation, updates
the current pointer and removes the job. Expired leases become claimable on
the same schedule as queued work. Failed attempts retry after 1, 2, 4 and 8
seconds. A fifth failure or expired final lease leaves a dead job.

Observation history is local and grows without pruning. It can miss intermediate
versions due to coalescing and bounded stream replay. There is no backfill or
account reconciliation yet. The worker checks the record key and validates the
record against the embedded package Lexicons, including strong reference
syntax. The referenced records are not fetched as part of validation.
Content hashes and repository signatures remain unchecked. These observations cannot establish trust, withdrawal or maturity.
