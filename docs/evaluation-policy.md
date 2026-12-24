# When can a client use a release?

Consider a dependency that has been available for a year. Today someone
publishes a new recipe for building it. Should an automated update accept
the recipe immediately?

Under the candidate policy below, the source keeps its history. The new
recipe needs its own review and its own observation history. A client that
only downloads the source can make a decision without considering the recipe.

This is one way to apply the [trust and maturity model](./trust-and-maturity.md).
It gives clients and AppViews common examples to test. The time limits are
local policy choices. Some of the evidence described here still needs a
record format.

## What the client asks for

Evaluate one action at a specified time against a named, versioned policy
and a fixed snapshot of evidence. For each action, the client names the
subjects it needs to accept.

| Action | Required subjects |
| --- | --- |
| Fetch reviewed source | Canonical release PURL and source archive digest |
| Use a reviewed recipe | That source and the exact build record, including its release reference and recipe bytes |
| Install a prebuilt binary | The source, recipe, resolved inputs and output digest required by the binary policy |

This first policy covers the first two actions. It cannot approve a binary
or a particular resolved dependency graph. A client asked to do either
reports missing coverage. It must never silently substitute the recipe check.

An artifact digest identifies the bytes reviewed. For a source archive
distributed through OCI, use the archive layer digest. Keep the manifest
digest separately as distribution evidence. Mirror URLs and tags can change
without changing the source. A different version with identical bytes has a
different release identity.

## Who can speak for a subject?

Start with direct grants from the client's configured trust roots. Each
grant identifies an auditor DID, an exact criterion reference (URI and CID)
and the subject kind it covers. Clients may supply that scope locally when
the published trust record cannot express it.

- If Alice trusts Bob and Bob trusts Carol, Alice can use Bob's reviews.
  Carol's reviews need an independent grant from one of Alice's roots.
- Require a full audit for each required criterion. A single authorized
  auditor is sufficient for each in this policy. Repeated records by the
  same auditor add no weight. Delta chains remain out of scope.
- Check the grant and audit at evaluation time. Withdrawing a grant removes
  that route to acceptance immediately. An independent audit can still
  satisfy the requirement. A new grant can explicitly accept earlier audits
  but starts a new period of continuous trust for ranking.
- Accept a violation only from an issuer authorized for that subject kind
  and criterion. An applicable violation blocks that subject even if another
  authorized auditor approved it. A later positive audit cannot clear it.

For this policy, keep a known block until the original issuer explicitly
withdraws the exact violation or the client records a local exception for
that finding and subject. Removing a trust grant alone does not clear an
existing block. Deleting a record without authenticated evidence of intent
cannot serve as a withdrawal. These choices deliberately make it harder
to clear a warning than to lose positive coverage.

An endorsement can move a candidate up a discovery list. No number of
endorsements satisfies an audit requirement or changes who can issue one.

## How old is the release?

For each subject, record the earliest time an accepted observer verified
both the authenticated identity binding and the relevant bytes. If they
arrive separately, use the later observation once the observer can link
the two. Keep the evidence for both. Do not combine one observer's metadata
timestamp with an unrelated observer's download.

For a recipe, verify the exact build record, its link to the selected
release and any referenced recipe artifact. If the recipe lives in the
source archive, verify the record's selection of that source and root.
An authenticated record on its own cannot start a clock for missing bytes.

A client can use only its own observations. If it accepts multiple witnesses,
one possible rule is to require a configured number of distinct observers.
Take each observer's earliest qualifying observation, then use the time
when the required number had all observed the subject. Repeated observations
by one witness count once. With too few witnesses the start time is unknown.

Elapsed time since that observation gives a lower bound on time since first
verified availability. It says nothing about continuous availability,
downloads or successful use. A client can cap ranking credit at its waiting
period. A release that has waited ten times as long need not outrank a
release with stronger review evidence.

## Decision order

Evaluate every required subject separately and keep all reasons. Combine
the results using the first applicable row below.

| Result | Condition | What changes the decision? |
| --- | --- | --- |
| Blocked | Known applicable violation, failed digest verification, or conflicting source digests for one release identity | Resolve the specific conflict or finding, or select verified bytes |
| Insufficient evidence | Missing required audit, unknown applicability, unsupported proof, missing observation history, or stale or incomplete required feeds | Obtain evidence or refresh the affected feeds |
| Waiting | Every required check passed except an elapsed-time threshold | Re-evaluate at the latest outstanding deadline |
| Accepted | All required subjects meet the policy | Re-evaluate when the evidence, policy or freshness changes |

Check conflicts before choosing a release by timestamp. Two records for
the same release and source digest do not create two witnesses. If the
digests disagree, retain both claims and report the conflict. A second
recipe for unchanged source is a separate choice.

The policy names the feeds needed to check for withdrawals and violations,
and the maximum acceptable age of their last verified synchronization.
A gap in one of those feeds makes a positive decision incomplete. Preserve
known blocks during a gap. An unsupported version range on a potentially
applicable violation leaves its applicability unknown.

A cached decision includes the action, exact subjects, policy version and
configuration, evaluation time, evidence references, observation times,
feed checkpoints and reasons per subject. Recheck on new evidence and
expire the cached result at the earliest audit or feed freshness deadline.
A waiting deadline is a time to check again, never an automatic approval.

## Worked example

A client requires seven days for source and two days for recipes. It trusts
one local observer, requires a source audit and a recipe audit, and checks
current feeds on each evaluation. Times are UTC at noon, with each day
representing 24 hours.

| Day | Event | Source | Selected recipe |
| ---: | --- | --- | --- |
| 0 | The observer verifies release metadata dated a year ago | Insufficient evidence | None |
| 2 | The observer verifies archive A and a trusted full source audit | Waiting until day 9 | None |
| 9 | All checks still pass | Accepted | None |
| 20 | The observer verifies recipe B for A and its trusted full recipe audit | Accepted | Waiting until day 22 |
| 21 | The client withdraws its only grant to the recipe auditor | Accepted | Insufficient evidence |
| 22 | The recipe waiting period elapses | Accepted | Insufficient evidence |
| 23 | Another directly trusted auditor supplies a full audit of B | Accepted | Accepted |
| 24 | A trusted source violation applies to A | Blocked | Accepted independently |

On day 24 the client blocks the combined action because it requires both
subjects. The recipe's own review remains visible. Replacing B with a new
recipe starts a new recipe clock and cannot resolve the source violation.
