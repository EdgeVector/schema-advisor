---
name: schema-advisor-plan-keys
description: "Design LastDB primary and alternate keys around the app's actual lookup and ordered-read queries."
---

# Plan keys

Write the schema draft and a queries JSON file. Each query should describe exact equality coordinates or an ordered read under a fixed hash. Mark an identity lookup only when its values are stable and uniquely identify the record.

Run `schema-advisor recommend "$draft" --queries "$queries" --env prod`. If a specific eligible query should supply the primary key, pass `--primary "$query_name"`. For an explicit plan, use `schema-advisor plan "$draft" --id "$identity_field" --ordered "$group_field" "$order_field" --env prod`.

Inspect the declared primary key, marked alternate fields, and `app_supplies_on_write`. The app supplies the primary key on writes and LastDB computes the alternate entries. Confirm each required query has a supported access path. Keep separate record types in separate schemas and preserve existing keys during a deliberate conversion.
