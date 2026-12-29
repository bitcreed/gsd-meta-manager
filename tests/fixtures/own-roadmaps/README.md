# Excerpts of this project's own roadmaps

This project keeps `.planning/` in a repository of its own, so a checkout of the code does not
hold it. These files are what the tests need from it, copied unchanged line by line:

| File | Excerpt of | Kept |
|---|---|---|
| `ROADMAP.md` | `.planning/ROADMAP.md` | everything up to the details of the open milestone's phases: the shipped milestones, with v1.0 to v1.2 as bare `Phase 01: Name (3 plans, complete)` lines inside `SHIPPED` collapses |
| `v2.0-ROADMAP.md` | `.planning/milestones/v2.0-ROADMAP.md` | the milestone and phase lists, then for phases 14 to 20 each heading, `**Goal**` and `**Depends on**` line |

Tests read them with `include_str!`, so a missing file stops the build.
