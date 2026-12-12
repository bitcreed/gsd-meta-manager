# Musk milestone pass: v2.8.0 Owner Inbox

_Renumbered from v2.5.0 to v2.7.0 on 2026-11-26 and to v2.8.0 on 2026-12-12 (marker was `MILESTONE-v2.5.0.md`, then `MILESTONE-v2.7.0.md`); v2.5.0, v2.6.0 and v2.7.0 shipped as gsd-core syncs meanwhile._

Run unattended from the Phase 34 discuss:pre hook (2026-11-14), `scope_cuts: defer`. No phase had
started. Owner of every item: the owner's recurring request ("find the missing UATs") and the
owner-commissioned report `.planning/research/OWNER-INBOX-UX.md`, whose OWN-01..23 and phase split
REQUIREMENTS.md adopts as written. Items the user asked for in this milestone are never cut, so
every verdict is `keep` **[inferred]**. The report already did the subtraction (section 2 "Cut on
purpose", section 6 OWN-F01..F08).

| item | owner | verdict | M-id | reason |
|---|---|---|---|---|
| Phase 34 (OWN-01..07, 09, 11..15) | report §5-6, owner request | keep | — | Core value: answers "find the missing UATs" in one call |
| Phase 35 (OWN-08, 10) | report §2 jobs 2-4 | keep | — | Decide/Fix/gate jobs the owner listed |
| Phase 36 (OWN-16..19, 23 part) | report §3.1-3.2 | keep | — | Dashboard surface; PROJECT core value "at a glance" |
| Phase 37 (OWN-20..23) | report §3.3-3.4 | keep | — | Act without leaving the TUI (PROJECT core value) |
| Merge 34+35 | — | keep separate | — | 34 alone is 13 requirements; merging breaks coarse granularity |

Totals: 23 requirements kept, 0 cut, 0 narrowed, 0 merged, 0 phases to backlog.

Run gsd-tools musk stats for the estimated savings.
