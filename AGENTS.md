# Working on display

display holds the display programs: the compositor that multiplexes one screen among mutually
distrusting clients, in `crates/compositor` and its program package `compositor_program`, and in
later work the display and keyboard drivers. For commits, naming and decisions, nife's skills under
[`notes/skills/`](https://github.com/nifeos/nife/tree/main/notes/skills) apply here too.

## This repository's rules

- **The contract pins stay in step with nife.** In `compositor_program`, the `moho_abi` and
  `user_mode_runtime` revisions must equal the revisions nife pins for the same crates, and
  `startup_page_contract` and `driver_process_contract` come from nife at the nife revision
  `compositor_program` names. An incompatible contract change lands in the contract crate first,
  then its pins in `compositor_program`, then nife's pin of `nifeos/display`, and then nife's own
  pins if they move.
- **A pin moves in a pull request of its own**, which names the revision it takes.
- **New names are provisional.** File paths, recipe keys, workflow and job names, and code names
  ship marked provisional until ruled.
- **Machine-local facts stay out.** Nothing true only of one person's machines goes in this public
  repository.
- **No contractions** in any text.

Commits end with a `Co-Authored-By:` trailer naming the model. Never use `git stash` or
`--no-verify`.

## What guards `main`

Two rulesets, in force. `main: pull requests and the shared checks` requires a pull request through
the merge queue, as a merge commit, with its review threads resolved, its branch up to date with
`main`, and the required checks green: `check / fmt`, `check / clippy`, `check / tests`,
`check / tests (32-bit)`, `check / coverage`, `check / standalone`, `check / supply-chain`,
`check / mutation-diff`, `proofs / kani`, `proofs / falsify`, `proofs / loom`, and
`hold / architect hold`. `main` is neither deleted nor force-pushed.
`tags: only the release workflow makes one` lets only the release App make, update or delete a tag.
The settings file of
[partsfoundry/crate-workflows](https://github.com/partsfoundry/crate-workflows) judges the rest.

Name of this file: provisional, after nife's `AGENTS.md`.
