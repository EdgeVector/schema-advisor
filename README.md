# Schema Advisor

> **Use `lastdb app review` instead.** Schema Advisor is built into the `lastdb`
> CLI: `lastdb app review`, `plan`, `recommend` and `rank` run the same advice
> with no separate install (see the
> [LastDB README](https://github.com/EdgeVector/lastdb#publish-an-app)).
> This standalone app is not listed on the App Registry, so the install command
> below does not work. The repository stays for its source and its agent skills.

Schema Advisor helps app developers name and type fields and design keys for LastDB.
It reads one signed public registry rank file for real usage evidence, then runs
offline against the bundled Schema Service vocabulary. LastDB validates the
declaration the app adopts. Usage comes only from signed app manifests (via that
rank file), never from device or install data. Canonical field names stay the
authority: usage only orders catalog examples and can flag promotion candidates.

## Install

Install LastDB and Python 3 on Apple Silicon macOS or Linux x86-64. From the
production stable registry, run:

```sh
lastdb app install schema-advisor --accept-install
schema-advisor --version
```

If your LastDB points to DEV, select production explicitly with `--env prod --channel stable`.
To use the development listing, select `--env dev --channel next` (requires runtime DEV configuration via `LASTDB_DEV_ENVIRONMENTS_JSON`, `LASTDB_DEV_ENVIRONMENTS_FILE`, `LASTDB_DEV_REGISTRY_BUCKET`, or `~/.config/lastdb/dev-environments.json`).

The installer verifies the signed listing and the downloaded executable against its pinned SHA-256 digest.

## Review and plan

```sh
schema-advisor review lastdb-app.json --env prod
schema-advisor review examples/issue.json --json --env prod
schema-advisor plan examples/issue.json --id issue_id --ordered project_id issue_created_at --env prod
```

Review recognizes common field aliases and casing variants. Include what a field
identifies or the units it uses so the advisor can check its description before
suggesting a canonical field. When the verified rank names schemas, review also
shows similar catalog schemas with score and link evidence, and may flag widely
used non-canonical names as promotion candidates (never auto-promoted).

The plan emits a `declaration` to put in the app manifest and `app_supplies_on_write`
for the primary key. Alternate keys are field marks (`field_keys`): LastDB computes
each entry from the record. In the example, LastDB stores one issue at its ID and
marks `project_id` as an alternate key ordered by `issue_created_at`.

## Recommend keys from queries

```sh
schema-advisor recommend examples/issue.json --queries examples/issue-queries.json --env prod
```

Describe each query as a lookup or an ordered read within a group. Mark a lookup
with `"identity": true` when the supplied coordinates are stable and uniquely identify
a record. Schema Advisor compares the eligible primary keys and marks the alternate
fields each choice needs. The output includes the recommended declaration, field
marks, and the values to supply on writes for the primary key. Pass `--primary QUERY`
to emit the declaration for a different eligible primary key.

## Rank

Print the verified signed ranking for a channel (default `stable`):

```sh
schema-advisor rank --env prod
schema-advisor rank --env dev --channel next --json
```

If the rank file cannot be fetched or verified, the command fails clearly. There is
no unverified or cached fallback.

## Source

The CLI shares the field advice engine, key validators, and rank verification from
LastDB. GitHub Actions builds the CLI and runs the example review, plan and
recommendation on Apple Silicon and Linux x86-64.

Each CI build also scores the local executable against synthetic cases for field
matching, draft size and limits, key planning, and the real PROD signed rank
files (plus DEV when runtime DEV config is present). The run summary shows the score and names any mismatches. Download
`advice-stress.json` in the platform artifact for the case details. To rerun the
same cases with an installed build, use
`python3 scripts/advice_stress.py --advisor /path/to/schema-advisor`.
