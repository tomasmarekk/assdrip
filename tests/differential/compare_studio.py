"""Compare trusted, isolated Studio integration-test outputs (Python 3.11+).

Run fabric_workflow, pattern_workflow and outfit_workflow once per build.
Each run has its own Home and three sibling folders named after the tests.
The inputs are disposable QA captures, never a user's library.
"""

from argparse import ArgumentParser
import hashlib
import json
from pathlib import Path
import re
import stat


WORKFLOWS = ("fabric_workflow", "pattern_workflow", "outfit_workflow")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def files_under(root):
    # Check each entry before descending or opening anything. Reject Windows
    # junctions as well as symlinks. Do not silently skip scan failures.
    files = set()
    pending = [root]
    while pending:
        path = pending.pop()
        info = path.lstat()
        require(not getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                and not stat.S_ISLNK(info.st_mode), "Redirected QA path")
        if stat.S_ISDIR(info.st_mode):
            pending.extend(path.iterdir())
        else:
            require(stat.S_ISREG(info.st_mode), "Unexpected QA file type")
            files.add(path)
    return files


def read(path):
    def unique(fields):
        obj = dict(fields)
        require(len(obj) == len(fields), "Duplicate JSON field")
        return obj

    return json.loads(path.read_bytes(), object_pairs_hook=unique)


def item_id(key, identities):
    require(re.fullmatch("[0-9a-f]{32}", key), "Invalid item ID")
    return identities.setdefault(key, len(identities))


def project(folder, piece, identities, records):
    # Verify both levels of content-addressed links before comparing data
    # independently of the random item ID and the hashes derived from it.
    manifest = folder / "project.assdrip"
    require(digest(manifest) == piece["hash"], "Invalid project digest")
    records.add(manifest)
    if "movement" in piece:
        require(digest(folder / "movement.bin") == piece["movement"], "Invalid movement map")
    doc = read(manifest)
    for item in doc["items"]:
        identity = item["id"]
        item["id"] = item_id(identity, identities)
        for edit in item["edits"]:
            sha = edit["sha256"]
            require(re.fullmatch("[0-9a-f]{64}", sha) and edit["path"] == f"edits/{sha}.json",
                    "Unexpected edit path")
            file = folder / edit["path"]
            records.add(file)
            require(type(edit["bytes"]) is int and file.stat().st_size == edit["bytes"]
                    and digest(file) == sha,
                    "Invalid edit digest or size")
            record = read(file)
            require(record.pop("item_id") == identity, "Edit belongs to a different item")
            require(set(edit) == {"bytes", "path", "sha256"}, "Unexpected edit reference")
            edit.clear()
            edit["record"] = record
    return doc


def preview(path, root, identities, files):
    doc = read(path)
    for piece in doc["pieces"]:
        piece["id"] = item_id(piece["id"], identities)
    for clip in doc["clips"]:
        name = Path(clip["path"])
        require(name in files, "Missing or redirected clip")
        clip["path"] = name.relative_to(root / "Home").as_posix()
    if doc["saved"]:
        name = Path(doc["saved"])
        require(name in files and name.name == "wardrobe.adwardrobe", "Missing saved wardrobe")
        relative = name.relative_to(root).as_posix()
        doc["message"] = doc["message"].replace(str(name), relative)
        doc["saved"] = relative
    return doc


def output_key(path, root, revisions):
    relative = path.relative_to(root)
    require("[revision]" not in relative.parts, "Reserved revision placeholder in output")
    for folder in revisions.values():
        if path.is_relative_to(folder):
            relative = folder.parent.relative_to(root) / "[revision]" / path.relative_to(folder)
            break
    return relative.as_posix()


def capture(root):
    entries = {}
    revisions = {}
    identities, item_ids = {}, {}
    files = files_under(root)
    records = set()
    payloads = size = 0
    for name in WORKFLOWS:
        folder = root / name
        require(folder.is_dir(), f"Missing {name}")
        outputs = sorted(p for p in files if p.is_relative_to(folder))
        for path in outputs:
            if path.name != "wardrobe.adwardrobe":
                continue
            doc = read(path)
            rev = doc.pop("revision")
            require(re.fullmatch("[0-9a-f]{32}", rev) and rev not in revisions,
                    "Invalid or repeated revision")
            revisions[rev] = path.parent / rev
            for i, piece in enumerate(doc["pieces"]):
                piece["hash"] = project(revisions[rev] / str(i), piece, item_ids, records)
            entries[path.relative_to(root).as_posix()] = doc
        for path in outputs:
            if path in records or path.name == "wardrobe.adwardrobe":
                continue
            if path.name == ".assdrip.lock":
                require(path.stat().st_size == 0, "Unexpected lock contents")
                continue
            key = output_key(path, root, revisions)
            if path.name in ("fitted.json", "raw.json"):
                value = preview(path, root, identities, files)
            elif path.suffix in (".adclip", ".admesh", ".bin", ".glb"):
                value = digest(path)
                size += path.stat().st_size
                payloads += 1
            elif path.name in ("motion.json", "profile.json"):
                value = digest(path)
            else:
                raise ValueError(f"Unexpected Studio output in {name}")
            require(key not in entries, "Duplicate normalized result")
            entries[key] = value
    require(len(item_ids) == 6 and len(records) == 16, "Incomplete project records")
    require(len(entries) == 108 and len(revisions) == 5 and payloads == 77 and len(identities) == 6,
            "Incomplete Studio evidence")
    return entries, size


def compare(reference, candidate):
    require(reference != candidate, "Use distinct outputs")
    before, old_size = capture(reference)
    after, size = capture(candidate)
    require(before.keys() == after.keys(), "Different Studio file sets")
    for key in before:
        # Keep JSON booleans, integers, floats and signed zeros distinct.
        require(json.dumps(before[key], sort_keys=True, allow_nan=False)
                == json.dumps(after[key], sort_keys=True, allow_nan=False),
                f"Different contents in {key}")
    require(old_size == size, "Payload size mismatch")
    for name in WORKFLOWS:
        log = name + ".log"
        require(report(reference / log) == report(candidate / log), f"Different {name} reports")
    print(f"Matched 5 wardrobes and 77 named payloads ({size} bytes), including their edit records.")


def run(executable, body, models, dress, root):
    """Run only the three local test workflows, each with a fresh output."""
    import os
    import shutil
    import subprocess

    require(executable.is_file() and dress.is_file(), "Missing test program or dress")
    require(re.fullmatch("[0-9a-f]{64}", body.name), "Use a generated Bodies/<hash> capture")
    files_under(body)
    root.mkdir(exist_ok=False)
    home = root / "Home"
    shutil.copytree(body, home / "Bodies" / body.name)
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("ASSDRIP_")}
    env.update(ASSDRIP_HOME=str(home), ASSDRIP_QA_HASH=body.name,
               ASSDRIP_QA_GARMENT=str(dress), ASSDRIP_QA_MODELS=str(models))
    for name in WORKFLOWS:
        log = root / (name + ".log")
        env["ASSDRIP_QA_OUTPUT"] = str(root / name)
        args = [str(executable), "--ignored", "--exact",
                "studio::interaction_tests::" + name, "--nocapture"]
        with log.open("xb") as output:
            result = subprocess.run(args, cwd=root, env=env, stdout=output,
                                    stderr=subprocess.STDOUT, check=False,
                                    creationflags=subprocess.CREATE_NO_WINDOW)
        require(result.returncode == 0 and b"test result: ok. 1 passed;" in log.read_bytes(),
                f"Expected one successful {name} test. See {name}.log in the run folder.")


def report(path):
    # The only variable part of a printed measurement is elapsed time.
    rows = []
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    for exact in ("running 1 test", f"test studio::interaction_tests::{path.stem} ... ok"):
        require(lines.count(exact) == 1, "Missing successful Studio test")
        lines.remove(exact)
    summaries = [line for line in lines if line.startswith("test result:")]
    require(len(summaries) == 1 and re.fullmatch(
        r"test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; "
        r"\d+ filtered out; finished in \d+(?:\.\d+)?s",
        summaries[0]), "Invalid Studio test result")
    lines.remove(summaries[0])
    for line in lines:
        if line:
            rows.append(re.sub(r" · accepted in [0-9.]+(?:ns|µs|ms|s)$", "", line))
    require(rows, "Missing Studio measurements")
    return rows


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path, help="Reference output or trusted test executable")
    parser.add_argument("candidate", type=Path, help="Candidate output or trusted test executable")
    parser.add_argument("--run", type=Path, help="Create this new scratch directory and run both tests")
    parser.add_argument("--body", type=Path, help="Isolated QA library's Bodies/<hash> directory")
    parser.add_argument("--models", type=Path, help="Directory holding the four pattern samples")
    parser.add_argument("--dress", type=Path, help="Local dress GLB")
    args = parser.parse_args()
    left, right = args.reference.resolve(strict=True), args.candidate.resolve(strict=True)
    require(not left.samefile(right), "Use distinct builds or output directories")
    if args.run:
        if not (args.body and args.models and args.dress):
            parser.error("--run requires --body, --models and --dress")
        body = args.body.resolve(strict=True)
        models = args.models.resolve(strict=True)
        dress = args.dress.resolve(strict=True)
        root = args.run.resolve()
        require(not root.is_relative_to(body), "Scratch output overlaps the QA capture")
        root.mkdir(exist_ok=False)
        run(left, body, models, dress, root / "reference")
        run(right, body, models, dress, root / "candidate")
        left, right = root / "reference", root / "candidate"
    compare(left, right)


if __name__ == "__main__":
    main()
