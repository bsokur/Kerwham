# Rust change evidence

Copy the relevant rows into the change review. Leave unmeasured work Pending or explain why it is inapplicable. This document contains no results. Use a known baseline commit and the exact candidate revision.

## Technical review

| Question | Evidence |
| --- | --- |
| Which API or failure changed? | Requirement, test, affected modules, affected callers and expected result |
| Who owns each resource? | Creator, valid interval, transfer, bound, final release and behavior on failure |
| What can block? | Thread, lock scope, wake-up path, quota, timeout and shutdown owner |
| Where is native safety proven? | Wrapper, input checks, lifetime, affinity, callback revocation, error return and paired release |
| Why is the abstraction needed? | Specific substitution, caller or measured benefit, plus a simpler alternative |
| How was the change checked? | Exact command, host, compiler, result, trace path and exceptions with justification |

## Allocation profile

Profile the same release workload on the same system. Record the profiler, scenario duration, sample rate, and CPU or timing cost of instrumentation. Keep uninstrumented results distinct.

| Measurement | Before | After | Reason for change |
| --- | --- | --- | --- |
| Allocations per second after warm-up | | | |
| CPU bytes copied per source frame | | | |
| Live encoded bytes and peak capacity | | | |
| Payload bytes retained only by the writer | | | |
| Maximum queue depth per handoff | | | |
| Oldest pinned packet age and release time | | | |
| Peak private working set during save | | | |
| CPU time per admitted frame and binary size | | | |
| Outstanding permits after all owners exit | | | |

Compare idle, warm-up, steady capture, F8, F9, stalled output and shutdown. Investigate unexpected deep copies, repeated per-frame heap growth, permits surviving all owners and unbounded queue growth. Confirm the saved file remains correct. Re-run the candidate without instrumentation using [the benchmark protocol](benchmark.md).

## Concurrency, properties and fuzz evidence

| Test | Inputs or controlled events | Passing observation |
| --- | --- | --- |
| Property model | Seeded packet sizes, IDRs, capacities, saves, pressure, resets and delayed callbacks | Index agrees with the reference model after every event. No bytes charged twice. One generation per snapshot. |
| Admission race | Stop immediately before and immediately after callback admission | Rejected work has no side effects. Accepted work finishes its release obligations before destruction. |
| Permit race | Writer retains an evicted group, then stalls, fails, cancels or completes | Permit remains until final reference. Cap never exceeded. All permits return after quiescence. |
| Full queues | Saturate all handoffs. Send Stop. Release blocked work through a barrier. | Priority stop is observed. No circular wait or detached worker. |
| Publication race | Cancel just before the serialized publication decision and again in a separate trial after the move | The first wins without a final file. The second preserves the published file. One terminal receipt each. |
| Fuzz trial | Owned settings, packet metadata or interval descriptors with synthetic values only | No panic, hang, invalid accepted state or over-budget allocation. Validate against the model where feasible. |

Start with 256 generated traces of up to 128 events per affected core change. For longer parser trials, a starting budget is ten minutes per target, 64 KiB input, 1 GiB process memory and a two-second case timeout. Adjust if the isolated runner or instrumentation requires it. These are test budgets, separate from recording targets. Run the regression corpus on normal stable CI, with a separate pinned development toolchain for longer fuzzing if needed.

Record seed, smallest failing input, concurrency schedule, toolchain, time budget, actual coverage and reproduction command. Add a named deterministic regression test. Do not check in personal media, process dumps or raw paths.

## Advisory record

Document the affected package and version, dependency path, advisory, runtime or build exposure, fix or temporary mitigation, responsible reviewer, expiry date and recheck result. No indefinite ignore. Audit external helpers and their provenance separately.
