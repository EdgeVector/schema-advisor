# Schema Advisor

> **Use `lastdb app review` instead.** Schema Advisor is built into the `lastdb`
> CLI: `lastdb app review`, `plan`, `recommend` and `rank` run the same advice
> with no separate install. This standalone app is not listed on the App
> Registry. The repository stays for its source and its agent skills.

Schema Advisor helps app developers name and type fields and design keys for LastDB.
It reads one signed public registry rank file for real usage evidence, then runs
offline against the bundled Schema Service vocabulary. LastDB validates the
declaration the app adopts. Usage comes only from signed app manifests (via that
rank file), never from device or install data. Canonical field names stay the
authority: usage only orders catalog examples and can flag promotion candidates.

## Use

```sh
schema-advisor review lastdb-app.json --env prod
schema-advisor plan examples/issue.json --id issue_id --ordered project_id issue_created_at --env prod
schema-advisor recommend examples/issue.json --queries examples/issue-queries.json --env prod
schema-advisor rank --env prod
```

`schema-advisor --help` lists the options.

## Source

The CLI shares the field advice engine, key validators, and rank verification from
LastDB. GitHub Actions builds the CLI and runs the example review, plan and
recommendation on Apple Silicon and Linux x86-64.
