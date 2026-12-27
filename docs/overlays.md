# Spaces and Pantry AppView overlays

An organisation can review a public crate privately. For example, Acme's
security team could publish an audit of a specific Tokio archive to its
engineering Space. Acme's developers would see that review alongside public
evidence. The public Pantry service would receive no copy of the audit.

This design extends the [local AppView](./appview.md). Space sync, authenticated
multi-user queries and upstream federation are proposed features.

## Who can read a Space?

The public AppView has no automatic access. Each author writes records to
their own PDS. The Space authority controls membership and coordinates
notifications. The public firehose does not carry these records.

For a member Space, an operator could run the following flow.

1. A member authorises a Pantry client or the organisation's sync service
   for the relevant Space through [Space permissions](https://atproto.com/guides/spaces-data).
2. The member's PDS issues a delegation token. The Space host exchanges it
   for a short-lived credential. The service uses the Space's writer list
   and authenticated reads to sync records from participating PDSs.
3. The service follows updates, renews credentials while authorised and
   reconciles gaps. A Spaces Jetstream service can perform this work if the
   organisation is willing to let that service read the data.

[Space sync](https://atproto.com/guides/space-sync) gives the service access
to plaintext. [Spaces](https://atproto.com/specs/space) provide access control
without end-to-end encryption. An organisation can keep that access on its
own infrastructure, or a developer can sync directly into a local index.
Delegating to a hosted service places that service inside the trust boundary.

## Selective public caching

```text
Public Pantry AppView                Acme engineering Space
  public registry observations         internal releases and recipes
  public audits and criteria           private audits, policies and SBOMs
             |                                    |
      selective reads                       authorised sync
             v                                    v
      public evidence cache               isolated Space index
                         \                 /
                          Acme overlay
                       local policy checks
                                |
                       developers and CI
```

The overlay can skip global firehose ingestion and a complete registry
replica. It stores selected public evidence, private state and the feeds its
policy requires. Artifact storage is an [optional separate service](./artifact-distribution.md).
The savings depend on the working set, history retention and feed coverage.

For the Tokio lookup, authenticate the caller, select permitted Spaces and
resolve the public PURL and archive digest. Fetch missing public records and
proofs upstream, verify them according to their origin, and join the private
audit locally on the exact subject. Evaluate direct grants, violations and
[policy](./evaluation-policy.md) locally. A public verdict cannot establish
Acme's approval. Keep recipe coverage separate from library coverage.

An upstream can omit a violation even when every returned record verifies.
Track checkpoints and freshness for mandatory feeds independently. Sync those
feeds directly where required. If coverage is incomplete, preserve known
blocks and withhold decisions that require the missing evidence.

## Isolation and revocation

- Preserve the full Space identity (authority, type and key), writer, collection,
  record key and CID for each version. Partition history, reverse links, search,
  sync cursors and derived results by scope. Identical PURLs or digests can
  join authorised evidence without merging access rights.
- Check each caller's access before returning records, search counts, reasons
  or cached results. A service credential cannot authorise all its users.
  Separately recognise the DIDs allowed to publish internal releases, grant
  audit authority, issue policy or approve exceptions. Membership alone grants
  none of those Pantry roles.
- When a member loses access, deny their subsequent reads and invalidate
  affected sessions and decisions. If the service loses its delegation, stop
  using it and require fresh authority before serving affected private data.
  Apply retention rules to local copies. Revocation cannot recall past exports.
- Never forward private names, search terms, policy, SBOMs or credentials
  upstream. Route by explicit origin. An internal miss must stay internal.
  Public lookups can still reveal dependency interests. Bulk replication
  trades storage for query privacy.
- Authorise private registry and cache reads independently. Keep private
  inventory out of public peer advertisements. Knowing a digest grants no
  access to a private copy.

An organisation can put a [dependency firewall](./dependency-firewall.md)
at this boundary. Team overlays can add constraints while preserving mandatory
organisation rules.
