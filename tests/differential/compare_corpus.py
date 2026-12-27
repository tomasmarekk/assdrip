"""Compare trusted garment_corpus JSONL reports without printing private model paths."""

from argparse import ArgumentParser
from itertools import zip_longest
import json
from pathlib import Path
import re


def unique_object(items):
    result = dict(items)
    if len(result) != len(items):
        raise ValueError("Duplicate JSON field")
    return result


def decode(text):
    return json.loads(text, object_pairs_hook=unique_object)


def count(value):
    return type(value) is int and value >= 0


def complete_motion(clips):
    if not isinstance(clips, dict) or not clips:
        return False
    for samples in clips.values():
        if not isinstance(samples, list) or not samples:
            return False
        previous = -1
        for sample in samples:
            if not (isinstance(sample, list) and len(sample) == 2 and all(map(count, sample))):
                return False
            frame, hits = sample
            if hits or frame <= previous or (previous == -1 and frame != 0):
                return False
            previous = frame
    return True


def complete(row, case):
    size = row.get("size")
    if not (count(row.get("faces")) and isinstance(row.get("pair"), bool)
            and isinstance(row.get("copy"), bool) and isinstance(size, list)
            and len(size) == 3 and all(type(x) in (float, int) for x in size)):
        return False
    if case.get("action") is None:
        return row["stage"] == "import"
    strain = row.get("strain")
    if not (isinstance(strain, dict) and count(row.get("crossed")) and row["crossed"] == 0
            and all(type(strain.get(k)) in (float, int)
                    for k in ("scale", "p01", "p99", "max", "maxRestMm", "maxFittedMm"))
            and isinstance(strain.get("maxEdge"), list) and len(strain["maxEdge"]) == 2
            and all(map(count, strain["maxEdge"]))):
        return False
    if row["stage"] == "motion":
        return complete_motion(row.get("clips"))
    return row["stage"] == "reference" and "clips" not in row


def record(line, case, profile, index):
    row = decode(line)
    if not isinstance(row, dict) or not count(row.pop("ms", None)):
        raise ValueError(f"Missing or invalid timing at row {index}")
    if row.get("file") != case["path"] or row.get("profile") != profile:
        raise ValueError(f"Unexpected file or profile at row {index}")
    error = row.get("error")
    if "error" in row and not (isinstance(error, list) and len(error) == 2
                               and all(isinstance(s, str) for s in error)):
        raise ValueError(f"Invalid error at row {index}")
    stage = row.get("stage")
    if stage not in ("import", "fit", "reference", "motion"):
        raise ValueError(f"Invalid stage at row {index}")
    if not error and not complete(row, case):
        raise ValueError(f"Incomplete result at row {index}")
    # Comparing serialized values also distinguishes false from 0 and -0.0 from 0.0.
    return json.dumps(row, sort_keys=True, allow_nan=False), bool(error)


def compare(cases, profile, reference, candidate):
    if not isinstance(cases, list) or not cases or not re.fullmatch("[0-9a-f]{64}", profile):
        raise ValueError("Expected a nonempty case list and the captured profile hash")
    failed = 0
    for index, (case, old, new) in enumerate(zip_longest(cases, reference, candidate), 1):
        if not isinstance(case, dict) or not isinstance(case.get("path"), str) or not old or not new:
            raise ValueError(f"Missing case or inconsistent report length at row {index}")
        expected, error = record(old, case, profile, index)
        actual, _ = record(new, case, profile, index)
        if expected != actual:
            raise ValueError(f"Reports differ at row {index}")
        failed += error
    return failed


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("cases", type=Path)
    parser.add_argument("profile")
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    try:
        cases = decode(args.cases.read_text(encoding="utf-8-sig"))
        if args.reference.samefile(args.candidate):
            parser.error("Provide two independent reports")
        with (args.reference.open(encoding="utf-8-sig") as old,
              args.candidate.open(encoding="utf-8-sig") as new):
            failed = compare(cases, args.profile, old, new)
    except OSError:
        parser.error("Cannot read the manifest or both reports")
    except (ValueError, RecursionError) as error:
        parser.error(str(error))
    print(f"Matched {len(cases)} records excluding elapsed time. Failed cases in each build: {failed}.")
    return 3 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
