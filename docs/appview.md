# Local AppView

Run `cargo run --locked -- appview.redb` from the repository root. One process
owns the redb file and runs discovery, four workers and a Hyper HTTP/1 service
with matchit routes. Set `PKG_PORT` to change the default loopback port of 8787.
The API is for trusted local users. Keep it off public networks.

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

- `/status` reports the last queued Jetstream sequence. A fresh database starts
  at the live tail with a null cursor. The cursor alone cannot show connectivity.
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
record collections. A single transaction advances the inclusive cursor and
schedules a refresh by AT URI. The job contains only the sequence and location.
Replays are ignored. A newer hint supersedes outstanding work for that URI,
including an in-flight request. Even a delete triggers the same lookup.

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
account reconciliation yet. The worker checks the URI, record type and presence
of a CID. It does not verify content hashes, repository signatures or full
Lexicons. These observations cannot establish trust, withdrawal or maturity.
