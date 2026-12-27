# Pantry dependency firewall

An [organisation overlay](./overlays.md) could limit which dependencies appear
in search, which releases a resolver can select, which bytes a mirror can
deliver and which builds CI accepts. These are separate decisions. Hiding
a version from search does nothing to an existing lockfile or local cache.
This design proposes enforcement points for Pantry. The current AppView
reports evidence and provides no enforcement.

## An example organisation policy

Acme wants developers to find only approved releases. Its policy requires a
permitted licence, a directly trusted source review and 14 days of verified
availability. A team using third-party recipes also requires a recipe review.
The following choices illustrate one possible policy.

| Evidence | Discovery | New resolution | Download and build |
| --- | --- | --- | --- |
| Active malware block | Hide | Deny | Deny and apply mirror quarantine rules |
| No permitted licence choice | Hide | Deny | Deny |
| Still within the waiting period | Hide | Defer | Defer until re-evaluated |
| Missing review, unknown licence or stale required feed | Hide | Hold for evidence | Hold for evidence |
| All applicable checks pass | Show | Eligible | Allow within the approved scope |

Apply filters before pagination, counts, autocomplete and version listings.
If no releases remain, omit the package. Direct lookups must apply the same
visibility rules. Give authorised reviewers a separate explanation that
identifies the failed rule and evidence without exposing hidden records to
other users.

### Licence expressions

Parse [SPDX expressions](https://spdx.github.io/spdx-spec/v2.3/SPDX-license-expressions/)
with their grouping and exceptions. Under a policy that allows MIT and excludes
GPL-3.0-only, `MIT OR GPL-3.0-only` has a permitted MIT choice. Record that
choice. `MIT AND GPL-3.0-only` requires both and fails. Evaluate `WITH` as
part of the licence expression. Missing, conflicting or unsupported evidence
requires review. The [Cargo index](./crates-io.md) alone cannot supply every
licence decision. Track where the declaration came from and which release
it covers.

### Recently indexed releases

Name the event that starts the clock. Acme's 14-day rule starts when an
accepted observer has verified both the release binding and archive bytes.
If metadata arrives on day 0 and the archive on day 3, the earliest eligible
time is day 17. A publisher's backdated timestamp cannot shorten the wait.
A separate local rule could require two days since Acme first indexed the
release. If Acme indexes it on day 16, both rules can pass on day 18 at the
earliest. Recheck all conditions then. Missing observation history leaves age
unknown. A new recipe has its own [maturity clock](./evaluation-policy.md#how-old-is-the-release).

## Enforcing a decision

1. **Resolve** only eligible versions. Check direct and transitive dependencies
   for the selected targets, features and build phases. Include build scripts'
   dependencies and proc macros. Use [activation facts](./cargo-dependencies.md)
   to explain which feature introduced a blocked edge. Require explicit approval
   to change requested features or rewrite a lockfile.
2. **Deliver** only authorised artifacts. Recheck requests by digest, cache
   hits, redirects under operator control and peer reads. A contextual licence
   restriction on one package must not become a global malware finding about
   shared bytes. Require sufficient release context for a contextual decision,
   or deny the request. Honour [digest blocks](./content-moderation.md) on
   every path.
3. **Build** only after checking the actual locked graph and artifact digests
   against current policy. A newly blocked pin fails the build with an
   explanation even if the archive is already cached. Keep the lockfile intact.
   Record the selected inputs and digests in the build's ingredients list.

### Cargo compatibility

A proposed Cargo gateway could expose a sparse index containing eligible
versions and direct its download URLs to the enforcing mirror. Preserve the
original checksums and archive bytes. Cargo's
[source replacement](https://doc.rust-lang.org/cargo/reference/source-replacement.html)
assumes equivalent sources. Filtering can make locked versions unavailable
or break resolution. Test client refreshes, cached index entries, offline
builds and locked resolution before offering this as a drop-in mirror.

An overlay controls only requests it receives. Managed CI also needs policy
checks for cached, vendored, Git and path dependencies, and controls on direct
network access where bypass must be prevented. A filtered registry alone
cannot enforce policy on an unrestricted developer machine.

## Policy authority and exceptions

Apply mandatory parent rules at every level. A team can extend the wait to
30 days, but shortening it requires authority from the organisation. A policy
can allow an emergency patch to bypass a waiting period. Bind the exception
to the rule, exact release and digest, applicable recipe or project, author,
justification and expiry. It grants no exemption from other checks.

Record the policy version, relevant scopes, evidence snapshot, decision time,
reasons and any exception. Invalidate affected decisions when grants, findings,
membership or policies change. Re-evaluate at freshness and exception deadlines.
