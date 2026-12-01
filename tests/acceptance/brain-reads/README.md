# Schema Advisor acceptance test: choosing a Brain record to read

An acceptance test asks a question from the developer's side of the CLI and checks the answer against an agreed outcome. This one answers a product question: when several existing schemas support the same lookup, does the advisor know when it has enough information to choose?

## The first three cases

Every request supplies the same operation: look up a record by slug and return its Markdown. The goal text is the only input that changes. Schema names and expected answers live outside the intent.

| Developer's goal | Required outcome |
| --- | --- |
| “Open the technical design for a component.” | Recommend exactly one read from `brain/Design`. |
| “Show the choice the team made and its rationale.” | Recommend exactly one read from `brain/Decision`. This catches an advisor that always picks Design. |
| “Open a record.” | Ask what kind of record to open, offer Design, Task and Decision, and leave the read plan empty. |

All three requests must produce an explicit empty write plan. The runner repeats all three with the catalog reversed to catch first-match bias. Six checks must pass. It compares structured decisions and selectable choices, allowing different question wording and choice ordering.

## Run it

From the repository root, with Cargo and Python 3.8 or newer installed:

```sh
cargo build --locked
python3 tests/acceptance/brain-reads/run.py --advisor target/debug/schema-advisor
```

The test starts the actual CLI in a fresh temporary directory. It passes two JSON files and expects one UTF-8 JSON object on stdout. Both a recommendation and a clarification are normal successful CLI exits. A crash, timeout, unsupported command, malformed response, or wrong answer fails the check. The runner exits 0 on success, 1 on contract failure, and 2 for an invalid command line or missing executable. The fixture requires no registry account, usage feed, local database, or network service.

```sh
schema-advisor advise --intent intent.json --catalog catalog.json --json
```

The first case sends this intent:

```json
{
  "goal": "Open the technical design for a component.",
  "reads": [{"lookup_by": "slug", "return": "markdown"}],
  "writes": []
}
```

Its minimum accepted answer is:

```json
{
  "status": "recommended",
  "reads": [{
    "schema": "brain/Design",
    "source_commit": "0e0338e97b29b8ecc87b9d75290b9eface0799de",
    "lookup": {"kind": "hash", "input_field": "knowledge_record_slug"},
    "return_fields": ["knowledge_record_markdown"]
  }],
  "writes": []
}
```

For the underspecified goal, an accepted answer is:

```json
{
  "status": "needs_clarification",
  "reads": [],
  "writes": [],
  "clarification": {
    "field": "record_kind",
    "question": "Which kind of record do you want to open?",
    "choices": ["brain/Design", "brain/Task", "brain/Decision"]
  }
}
```

## Where the facts come from

- `catalog.json` is a small, fixed projection of three declarations in the [Brain manifest](https://github.com/EdgeVector/brain/blob/0e0338e97b29b8ecc87b9d75290b9eface0799de/lastdb-app.json). It includes the publisher-qualified names, purposes, field names, types, descriptions, and primary key kind. These are the only three candidates in this fixture.
- The manifest identifies the primary key as a hash. The producer's [slug lookup](https://github.com/EdgeVector/brain/blob/0e0338e97b29b8ecc87b9d75290b9eface0799de/src/record.ts#L829-L843) establishes that Brain supplies the slug as its hash input. The fixture records that evidence so the advisor can propose the actual lookup.
- The pinned [LastSeek manifest](https://github.com/EdgeVector/lastseek/blob/4e708a0b557c606a1163b670ad71dca36a8beed2/lastdb-app.json) declares read access to all three. This independently grounds the cross-app example. It supplies neither an input hint nor a measured usage count.
- For this test, `source_commit` identifies the producer revision behind a recommendation. A production registry adapter will also need to verify the schema's portable definition ID.

## How to introduce the test

1. **Record the baseline.** At [advisor commit 71183c1](https://github.com/EdgeVector/schema-advisor/commit/71183c1d78a1e741823acff0249d2aa3392f859f), the compiled CLI exits 2 with `unrecognized subcommand 'advise'`. The runner reports 0/6. The suite is standalone while the verb is under development.
2. **Implement the smallest command that earns a pass.** Read the intent and injected catalog, filter by the requested lookup and return field, then use the developer's goal and schema descriptions to resolve record kind. If several compatible kinds remain, return the structured clarification. Nothing in this contract requires a particular ranking algorithm.
3. **Make six green checks a required CI step.** Run them against the same built binary as the existing CLI smoke tests. The next independent test should seed a fresh LastDB through Brain, grant the consumer read access, fetch by slug through the app path, and compare the returned Markdown with the seeded value. That will verify a property this discovery test cannot establish: a real cross-app read works.
