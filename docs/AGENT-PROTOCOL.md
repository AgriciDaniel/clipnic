# How a Clipnic room works

Atlas is the default lead. In Studio, a recognized mention takes priority over a manual selection. One clear area goes to its specialist. For example, Vega handles a silence cut and the colourist handles grading. A greeting needs only one reply. A transcript edit with captions calls Atlas, Vega and Lumen. Nova can also coordinate a team.

## One request, one round

When the lead has no helpers, Clipnic sends one turn. When Atlas or Nova has helpers, the lead plans while the specialists independently check their own areas. Both the plan and the reviews run in read-only mode. The lead gets one final turn in the conversation's original mode to resolve disagreements, make authorized changes and verify them.

A round admits up to three helpers. Set `CLIPNIC_MAX_HELPERS` from 1 to 3 to limit concurrent helpers across conversations. Extra assignments wait for a slot. The room stays busy until the work and final reply finish. The app collects all completions in a polling cycle before advancing the queue. If the lead fails, the app abandons further handoffs for that round.

When a specialist leads a sequential review, each reviewer receives the original request and all preceding replies, even on a resumed session.

## What travels between agents

The runtime owns the IDs, attempts and outcome. Task and result JSON use `schema_version` equal to `clipnic.a2a.v1`. The protocol rejects unknown fields.

* An `AgentTask` identifies the conversation, parent turn, assignment, sender and recipient. It carries a goal, mode, owned paths, context references, verification instructions, time limit, attempt limit and a key that stays the same on retry.
* A read-only task owns no files. A scoped writer must name project-relative paths. The path check rejects duplicates, parent and child overlaps, absolute paths and traversal. Conflicting writes must run separately. Studio currently assigns only read-only reviews in parallel.
* A specialist returns a summary and lists of artifacts, checks and disagreements. Clipnic preserves plain text as the summary if a provider does not return this JSON shape.

```json
{"summary":"One cut crosses a word.","artifacts":[],"checks":["Compared the cut with the transcript."],"dissent":["Keep the first pause."]}
```

* The runtime adds the parent turn, task, agent, attempt, status and optional error to form an `AgentResult`. Status values are `ok`, `needs_human_approval`, `failed_retryable`, `failed_terminal`, `env_broken`, `cancelled` and `timed_out`. The final prompt includes the plan, every completed report and the original request.

## Steering, stopping and failures

A `steer` signal carries the parent turn, sequence and instruction. Clipnic asks every active engine in the conversation. Each receipt names its target. Acceptance means the engine acknowledged delivery. If any target defers or disconnects, the app queues the message once. A partial delivery can therefore appear again in the follow-up.

A `cancel` signal carries the parent and reason. Stop cancels the conversation's active handles, abandons pending steers and clears queued work. It also cancels app productions started for the active conversation's project and requests closure of worker tabs delegated from that conversation. A worker still starting receives cancellation when its handle arrives. Replace and confirmed Stop and send preserve other queued messages.

Each interactive attempt has a 300 second wall-clock limit. Set `CLIPNIC_TASK_TIMEOUT_SECS` to a positive integer to change it. The app checks elapsed time on its background tick and cancels expired handles. A failed or expired parallel helper gets one retry with the previous error at the end of its brief. A second failure returns a structured error to the lead. A deliberate stop never requests a retry. Production units keep their own deadlines.
