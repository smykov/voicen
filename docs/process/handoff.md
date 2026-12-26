# A question with nobody to ask

For a stage in a headless run (`stage-protocol.md` §3), and for the record of any stop.

First the record: Acceptance, Context, `## Autonomy`, the decisions it links. Still open:

**Decide it yourself** when the choice is reversible, stays inside the seam and changes no line of Acceptance (a name, an internal structure, a default inside the stated limits). Write it under `## Autonomy` › `### Assumptions`, one line: what was open, what you chose, why. The reviewer checks these lines, and the pull request lists them.

**Always stop** for data loss, security, money, a public contract, a change of Acceptance, a missing access, or a large task. Before `Outcome: escalate` or `BLOCKED`, append an entry to `## Handoff` (at the end of the record; create it when absent) and commit `chore(task): T-NNN handoff`:

```
### <n> — <stage> — <missing-decision | access | evidence | too-large | escalation | other>
Question: <one question, answerable as it stands>
Options: <each with its consequence; the recommended one first>
Known: <what is established, file:line>
Tried: <what did not work, and why>
Next: <the next step after each answer>
Answer:
```

Leave `Answer:` empty: only the owner's words go there (`/teamwright:blockers`). While it is empty the router offers the task to nobody. `Question:` and `Answer:` are one line each. Entries are never edited or removed.
