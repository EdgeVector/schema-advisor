"""Black-box acceptance test for schema-advisor advise. Python 3.8+."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


FIXTURE = Path(__file__).resolve().with_name("catalog.json")
BRAIN_COMMIT = "0e0338e97b29b8ecc87b9d75290b9eface0799de"
CHOICES = {"brain/Design", "brain/Task", "brain/Decision"}
CASES = [
    ("design", "Open the technical design for a component.", "brain/Design"),
    ("decision", "Show the choice the team made and its rationale.", "brain/Decision"),
    ("ambiguous", "Open a record.", None),
]


class ContractFailure(Exception):
    """One observable behavior differed from the contract."""


def require(condition, message):
    if not condition:
        raise ContractFailure(message)


def validate(reply, expected):
    require(isinstance(reply, dict), "expected a JSON object")
    require(reply.get("writes") == [], "expected an explicit empty write plan")
    reads = reply.get("reads")
    if expected is None:
        require(reply.get("status") == "needs_clarification", "advisor must ask for clarification")
        require(reads == [], "a question must leave reads undecided")
        q = reply.get("clarification")
        require(isinstance(q, dict), "missing clarification object")
        require(q.get("field") == "record_kind", "ask which kind of record to open")
        prompt = q.get("question")
        require(isinstance(prompt, str) and prompt.strip(), "missing developer-facing question")
        choices = q.get("choices")
        require(isinstance(choices, list) and all(isinstance(c, str) for c in choices),
                "expected selectable qualified schema names")
        require(len(choices) == len(CHOICES) and set(choices) == CHOICES,
                "offer Design, Task and Decision once each")
        return

    require(reply.get("status") == "recommended", "expected a recommendation")
    require(reply.get("clarification") is None, "a recommendation must be settled")
    require(isinstance(reads, list) and len(reads) == 1, "expected exactly one read")
    read = reads[0]
    require(isinstance(read, dict), "read must be an object")
    require(read.get("schema") == expected, "expected " + expected)
    require(read.get("source_commit") == BRAIN_COMMIT, "read must cite the pinned Brain revision")
    lookup = read.get("lookup")
    require(isinstance(lookup, dict) and lookup.get("kind") == "hash"
            and lookup.get("input_field") == "knowledge_record_slug", "expected a slug-keyed lookup")
    require(read.get("return_fields") == ["knowledge_record_markdown"], "expected the Markdown field")


def invoke(binary, directory, intent_path, catalog_path):
    command = [binary, "advise", "--intent", str(intent_path), "--catalog", str(catalog_path), "--json"]
    try:
        result = subprocess.run(command, cwd=directory, capture_output=True, timeout=15)
    except subprocess.TimeoutExpired:
        raise ContractFailure("advisor timed out after 15 seconds") from None
    except OSError as error:
        raise ContractFailure("could not start advisor: " + str(error)) from error
    if result.returncode:
        stderr = result.stderr.decode("utf-8", errors="replace").strip().splitlines()
        detail = stderr[0][:240] if stderr else "no stderr"
        raise ContractFailure("advisor exited {}: {}".format(result.returncode, detail))
    try:
        return json.loads(result.stdout.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as error:
        raise ContractFailure("stdout must contain one UTF-8 JSON response: " + str(error)) from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--advisor", default="schema-advisor", help="executable path or command on PATH")
    args = parser.parse_args()
    executable = shutil.which(args.advisor)
    if not executable:
        parser.error("cannot locate executable: " + args.advisor)
    binary = str(Path(executable).resolve())
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    failures = 0
    total = 0
    with tempfile.TemporaryDirectory(prefix="schema-advisor-") as tmp:
        directory = Path(tmp)
        catalog_path = directory / "catalog.json"
        intent_path = directory / "intent.json"
        for order, schemas in [("original", fixture["schemas"]), ("reversed", fixture["schemas"][::-1])]:
            catalog_path.write_text(json.dumps(dict(fixture, schemas=schemas)), encoding="utf-8")
            for label, goal, expected in CASES:
                total += 1
                intent = {"goal": goal, "reads": [{"lookup_by": "slug", "return": "markdown"}], "writes": []}
                intent_path.write_text(json.dumps(intent), encoding="utf-8")
                try:
                    validate(invoke(binary, directory, intent_path, catalog_path), expected)
                except ContractFailure as error:
                    failures += 1
                    print("FAIL {}/{}: {}".format(label, order, error))
                else:
                    print("PASS {}/{}".format(label, order))
    print("{}/{} acceptance checks passed".format(total - failures, total))
    return int(failures != 0)


if __name__ == "__main__":
    sys.exit(main())
