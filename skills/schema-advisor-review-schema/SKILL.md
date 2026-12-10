---
name: schema-advisor-review-schema
description: "Review LastDB schema fields, types, and names using Schema Advisor and interpret signed registry usage evidence."
---

# Review schema

Point the standalone CLI at the exact manifest or schema draft, for example `schema-advisor review lastdb-app.json --env prod --json`. Include field meanings, identity and units where relevant. Read the canonical-name and type suggestions alongside the catalog examples and their usage evidence.

A common catalog field is evidence about existing conventions. Check that the candidate's meaning matches the app's field before adopting it. A promotion candidate is advisory, and a rewrite of a stored schema still needs the existing data and key layout considered.

Use `schema-advisor rank --env prod --json` when you need the verified signed usage ranking itself. If rank verification fails, report the missing evidence. Use the shipped LastDB CLI's app advisor commands where that is the installed interface.
