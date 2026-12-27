# Digest-based content moderation

A peer can decide whether to fetch, retain or share bytes without knowing
which package uses them. These are three separate decisions. A mirror may
keep a quarantined sample for investigation while refusing every download.
An operator who wants no local copy can purge it and retain the block.

This is a proposed policy for [caches and peers](./artifact-distribution.md#read-through-caches-and-peer-discovery).
The current AppView and Lexicons do not implement moderation subscriptions
or artifact serving.

## What a list contains

The sole matching key is the algorithm and digest of the exact bytes. A
simple list can contain just those keys if its authenticated envelope supplies
the issuer, reason and revision. A feed with individual findings might express
one entry like this. The example illustrates the data, without prescribing a
wire format.

```json
{
  "id": "finding-42",
  "subject": {
    "algorithm": "sha256",
    "digest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
  },
  "reason": "malware"
}
```

The peer verifies the issuer and revision before applying an update. Keep
the issuer, finding ID and revision alongside the local decision so an operator
can explain a refusal and match a correction to the original finding. Reports,
package versions and investigation notes can accompany a finding as evidence.
Peers need only the digest to look up a decision once the feed is applied.

The same bytes match under every name, tag, mirror and release. Repacking an
archive changes its digest and requires another finding. A compromised account,
misleading package name or restriction tied to a particular distribution belongs
in [package or publisher moderation](./lexicon-model.md#labels-and-independent-assertions).
A digest alone cannot tell a peer whether it has a particular licence or whether
a restriction applies in its jurisdiction.

## Operator subscriptions

Operators select the issuers and reasons they accept and map them to local
actions. A subscription bundle can group providers for convenience. Operators
should be able to inspect which issuers it authorizes and for what purposes.
An example public mirror might use these rules.

| Accepted finding | Fetch and retain | Advertise and serve |
| --- | --- | --- |
| Suspected malware | Pause new fetches and hold existing copies for review | Suspend |
| Confirmed malware | Purge by default or isolate an explicitly retained forensic copy | Deny |
| Applicable redistribution restriction | Refuse new fetches and purge if retention is disallowed | Deny |
| Vulnerability advisory | Keep according to ordinary retention policy | Warn if sharing is otherwise permitted |

The example defaults to withholding unassessed content from public sharing.
An operator can require a trusted audit for admission or use audits to select
what to pin. A positive audit, high reputation or retention pin cannot override
an applicable distribution block. A clear list lookup alone establishes neither
safety nor redistribution rights.

## Enforcing a block

Apply an accepted block to the local digest index first. Every serving path
checks that index, including cache hits, direct peer reads, range requests and
OCI downloads. Refuse new reads immediately, stop active transfers where
possible, cancel queued replication and withdraw provider advertisements.
Invalidate any downstream caches under the operator's control. A stale peer
advertisement must never bypass the local check.

For OCI, evaluate the manifest and each blob independently. If a manifest
is blocked, innocent shared layers can still be served for other bundles.
If a layer is blocked, refuse that layer through every manifest and stop
offering complete bundles that require it. A blocked recipe does not by itself
implicate the source archive.

Remove quarantined objects from ordinary cache access. Keep any authorized
forensic copy in isolated storage inaccessible to the serving process, with
restricted access and a retention deadline. After deletion, preserve the
digest decision so a cache miss cannot fetch the object again.

## Updates, outages and clearance

Persist the last authenticated revision per issuer and reject rollback.
Detect missing updates and resynchronize from an authenticated snapshot.
For a conservative public mirror, keep existing blocks and pause new admissions
and public sharing when a required feed is stale or incomplete. Operators
choose feed freshness limits and which feeds are mandatory.

A retraction clears only the issuing provider's finding. Re-evaluate all
remaining restrictions and local holds before sharing again. Expiry, loss of a
subscription or disappearance of a finding should trigger review. For confirmed
malware, require explicit local clearance before releasing quarantine. Recheck
the digest and current policy before restoring advertisements or downloads.

These decisions apply to the operator's own copies. Other peers independently
enforce their subscriptions, and a withdrawal cannot recall bytes already sent.
