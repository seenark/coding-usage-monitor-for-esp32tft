## Agent skills

### Issue tracker

Issues and specs live in `.scratch/<feature>/`. See `docs/agents/issue-tracker.md`.

### Triage labels

Use canonical triage labels from `docs/agents/triage-labels.md`.

### Domain docs

Use the single-context layout. See `docs/agents/domain.md`.

## Workflow

Every change runs these stages in order, one stage at a time:

1. **grill**: interview the user until every design decision is settled (`grill-with-docs` skill). Done when the user confirms shared understanding.
2. **to-spec**: write the spec from the settled decisions (`to-spec` skill). The user accepts the proposed test seams: choose them, record them in the spec's Testing Decisions, and skip the seam confirmation question. Done when the user approves the spec.
3. **to-tickets**: split the approved spec into tickets (`to-tickets` skill). Done when the user approves the tickets.
4. **implement**: build the approved tickets with `/poteto`.

The stage skills are user-invoked: a stage starts when the user (or chief-mate) sends `/skill:<name>`. When the next stage's skill is not loaded in your context, stop and ask the user to run `/skill:<name>`; the stage still runs.

Advance to the next stage only after the current stage's completion condition holds. Skip or merge a stage only when the user explicitly says so for that change. A message from chief-mate that says "I agree" or "I approve" counts as the user's approval for that stage.

## Deploy

Deploy target, host paths, and update steps live in `deploy.md` at the repo root. It is git-ignored (local only); read it before any deploy.
