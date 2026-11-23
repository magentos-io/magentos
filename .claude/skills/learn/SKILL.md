---
name: learn
description: At the end of a session, turn what went wrong or was corrected into the most durable fix (a check, a hook, a skill step, a line in AGENTS.md or docs, or a personal memory) and propose each change as a diff for the developer to accept. Use when the developer runs /learn or asks to record the lessons of a session.
disable-model-invocation: true
---

# Learn from a session

A lesson written as prose is the weakest way to keep it. `docs/AGENT_HARNESS.md`
orders the layers that hold Magentos's rules: the code itself, deterministic
checks, hooks, then skills and `AGENTS.md`. This skill moves each lesson of the
session as high in that list as it will go. It never keeps a log of mistakes:
Git already records what was fixed, and a log grows stale and has to be read
again on every session.

## 1. Collect the lessons

Go through the whole session and list what would have saved time had it been
known at the start:

- the developer corrected you, or refused a tool call and said why;
- a check, a test, a hook, or the build failed for a reason specific to this
  repository, not a plain typo;
- you searched for a long time for something that a sentence would have told you;
- a decision was taken that later sessions must follow.

Drop what the code, `git log`, or an existing doc already says, and what only
mattered to this task. If nothing is left, say so and stop: a session without
a lesson is the normal case.

## 2. Place each lesson

Take the first layer that can hold it:

1. **The code or a check.** Could an API, a type, a clippy rule in `clippy.toml`,
   a test, or a case in `xtask/tests/architecture.rs` make the mistake
   impossible or fail on it? Propose that change. It is the best outcome even
   when it costs more than a sentence.
2. **A hook.** Is it a mechanical rule about which files or commands are
   allowed, which `.claude/hooks/guard.mjs` could refuse or ask about? Propose
   the change to the hook. The guard asks the developer before any edit there.
3. **A skill.** Is it a step missing from `add-contract-field`,
   `add-state-table`, or `add-mutation-route`? Add the step where it belongs,
   pointing to the check or command rather than restating the rule. A new
   procedure that spans several crates may deserve a new skill, listed in
   `docs/AGENT_HARNESS.md` and `AGENTS.md`.
4. **`AGENTS.md` or a page in `docs/`.** Is it a rule for every contributor that
   needs judgment? Prefer the page in `docs/` that covers the subject, and
   touch `AGENTS.md` only for what every session must know. Keep `AGENTS.md`
   under 100 lines: if a line goes in, look for one that can move to `docs/`.
   Check first that the rule is not already there in other words, and reword
   the existing line instead of adding a second one.
5. **Your own memory, outside the repository.** Is it about this developer's
   machine, tools, or way of working, such as a local service that is off or a
   shell quirk? Save it in your persistent memory, following its own rules, and
   update an existing memory before creating one.

When a layer changes a rule that a lower layer states, update or remove the
lower one too, so the same rule never lives in two places that can disagree.

## 3. Propose, then apply

Do not write any file in the repository before the developer accepts it.
Show the lessons as one short list, each with:

- the lesson in one sentence, and the moment of the session it comes from;
- the layer chosen, and why the layers above it cannot hold it;
- the diff, or for a check or a hook, what it would refuse and the files it
  touches.

Apply only what the developer accepts. A new check or hook is code: write its
test, and run `cargo xtask check` (or `--no-test` without PostgreSQL, saying
the tests did not run). Memories outside the repository can be saved without
asking, but list them too.

Do not commit. End with the list of files changed, and leave the commit to the
developer, as `AGENTS.md` asks.
