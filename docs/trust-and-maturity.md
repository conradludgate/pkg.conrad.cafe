# Trust, release maturity, and evaluation policy

The protocol carries attributable evidence about exact subjects. Clients choose
how that evidence affects discovery, ranking, and acceptance. Library and build
audits have [separate coverage](./lexicon-model.md#library-and-build-audit-scope).
A reputation score does not replace the audits required by a client's policy.

This document describes the intended evidence boundaries and candidate evaluation
policies. The current Lexicons do not yet implement all of these concepts.
No ranking algorithm, maturation period, decay rate, or acceptance threshold is
fixed by this design.

## Audits, endorsements, and auditor trust

These statements have different meanings:

| Statement | Meaning | Treatment over time |
| --- | --- | --- |
| Audit | Exact subject assessed against an exact criterion | Historical evidence; current applicability and freshness depend on policy |
| Endorsement | Issuer recommends a subject | Can decay unless reaffirmed |
| Auditor trust | Issuer accepts an auditor for specified criteria | Can mature before gaining ranking influence; withdrawal ends the grant |

An endorsement renewal signals continued recommendation. It must not imply a
new review occurred. An auditor completing another review does not automatically
reduce the validity or coverage of previous reviews. Endorsements are a proposed
claim type; their representation and lifecycle still need specification.

## Candidate reputation ranking

Personalized PageRank or an EigenTrust-style calculation could rank auditors
relative to a client's chosen trust roots. That influence could then contribute
to rankings of endorsed library releases or builds. A disconnected set of newly
created accounts should not manufacture influence simply by endorsing one
another. Roots, propagation limits, and treatment of collusion remain policy and
evaluation questions; a graph algorithm alone does not establish Sybil resistance.

A candidate policy gives each issuer a bounded endorsement budget. An issuer
recommending a few subjects gives each more weight than one recommending many.
The normalization unit must be defined: counting every record or release would
allow duplicate records and release frequency to distort the budget. Audit count
is not an endorsement budget and is not, by itself, a measure of review quality.

Reputation is scoped to criteria and subject kinds. Source-review reputation does
not automatically establish build-review expertise. Propagating influence for
ranking does not authorize another auditor to satisfy an acceptance requirement.
Any delegation of acceptance authority needs explicit semantics and local policy.

Background: [EigenTrust](https://nlp.stanford.edu/pubs/eigentrust.pdf) normalizes
outgoing trust and weights it by the reputation of the assigning peers. Applying
that idea here is a proposal, not an implemented protocol guarantee.

## Separate clocks

### Trust maturation

A new trust edge may gain ranking influence gradually. This can limit sudden
endorsement bursts, but cannot prevent an attacker from preparing accounts and
relationships in advance. Reposting an unchanged edge must not make it appear
older. Withdrawing and recreating an edge must not silently restore its previous
period of continuous trust.

### Endorsement decay

An endorsement may lose ranking weight as it ages. A deliberate reaffirmation
can renew a recommendation, but record replacement or automated reposting alone
should not masquerade as fresh review evidence. The evaluator must define what
counts as renewal and how it handles repeated or conflicting statements.

### Release maturity

Maturity belongs to an exact release subject and its artifact digest. A new
release from an established publisher may benefit from publisher reputation,
but does not inherit the exposure time of older releases. Changed source bytes
require a new maturity assessment. Mirroring identical bytes does not reset
their observed history or create another independent endorsement.

Library and build subjects mature separately. A new recipe does not erase the
history of unchanged library source, and old source does not establish exposure
for a new recipe. Likewise, reviewing a recipe does not establish maturity for
every binary produced from it.

Elapsed time is a limited signal. An unnoticed malicious release can remain
available for years. Policy should cap credit for passive age and distinguish it
from independent review or credible exposure. Usage attestations could provide
additional evidence later, but unauthenticated download counts should not be
treated as independent users or successful deployments.

### Audit freshness and maintenance health

An audit remains a statement about the subject and criterion assessed. Whether
it remains sufficient today is a policy question. Review of unchanged source
can have a different freshness requirement from a claim about currently known
vulnerabilities.

Maintenance health is separate from release age. A quiet library with no known
actionable problems may be complete and stable. Long-unresolved applicable
vulnerabilities, broken supported environments, or dependency support problems
can indicate poor maintenance. Time since the last upload alone is insufficient.
Responsiveness measures need identifiable problems, applicability, observation
history, and evidence of resolution; frequent releases are not proof of health.

## Authenticated time and history

Keep author-claimed event time separate from observer time. A record's
`createdAt` does not prove how long its contents or an artifact were public.
An AppView can conservatively use its own first verified observation, recording
the observer, exact subject, event kind, time, and supporting evidence.

Seeing an authenticated release record establishes a metadata observation.
Claiming artifact availability additionally requires retrieving and verifying
the bytes. These timestamps must remain distinct so lazy metadata ingestion
does not manufacture years of artifact exposure. A single retrieval establishes
availability at that observation, not continuous availability or real-world use.

Different AppViews can have different observation histories and therefore
different maturity scores. An imported timestamp is another observer's assertion,
not an objective publication date. Portable signed observation receipts and
witness policies are possible later extensions if cross-AppView agreement is
needed. They are not prerequisites for conservative local observations.

Retain the evidence used by decisions and enough lifecycle history to distinguish
continuous trust, renewal, supersession, withdrawal, and recreation. An archived
authentic claim is not automatically a currently acceptable claim. The protocol
must define withdrawal and revocation targets, authorization, and the effect of
deletion before an evaluator can rely on these transitions.

Authenticated withdrawals and applicable revocations take effect without a
gradual decay period. Applicable violations must be evaluated promptly under the
acceptance policy; a high reputation or mature release must not mask them.
Negative evidence must not disappear merely because a ranking half-life elapsed.
Stale or incomplete ingestion must be exposed as such, rather than interpreted
as evidence that no withdrawal or violation exists.

## Protocol commitments and policy choices

| Evidence or semantics to specify in the protocol | Tunable evaluator policy |
| --- | --- |
| Exact library, build, and output subjects with immutable evidence bindings | Credit assigned to publisher reputation and release exposure |
| Distinct audit, endorsement, and trust meanings; exact criteria | Criterion weights, trust roots, endorsement budgets, and propagation depth |
| Withdrawal, revocation, supersession, and renewal semantics | Maturation curves, freshness requirements, and acceptance thresholds |
| Publication identity, conflict detection, and release lifecycle | Response to conflicting or yanked releases |
| Authenticatable claims and clearly distinguished time evidence | Which observers to trust and how much passive age counts |
| Precisely targeted violations and resolution evidence | Severity and maintenance-response policies |

Record formats should preserve facts rather than embed half-lives or a universal
reputation score. AppViews may index derived scores, but results should identify
the policy and its version, evaluation time, evidence references, freshness and
completeness limitations, and separate library/build coverage. Reproducing a
historical result also requires its policy configuration and evidence snapshot.

## Worked policy

[When can a client use a release?](./evaluation-policy.md) follows one
source release and a later build recipe through review, waiting, loss of
auditor trust and a source violation. It proposes a conservative first
policy and identifies which evidence a client needs to explain its decision.

## Implementation boundary

First specify exact subjects, criterion binding, lifecycle semantics, and the
evidence needed to authenticate records. Preserve verified observation history
and policy-labelled decisions in the AppView. Ranking and maturation experiments
can then change without redefining the claims already published.

Open work includes the endorsement schema, revocation and release-conflict rules,
delta and violation precedence, and observation retention and resynchronization.
Portable witnesses, usage attestations, richer maintenance signals, and concrete
ranking algorithms remain extensions to evaluate. The draft Lexicons and their
examples do not yet encode this complete model.
