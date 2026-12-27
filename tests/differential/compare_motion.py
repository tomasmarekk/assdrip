"""Replay a trusted, disposable Studio motion library in both release test programs.

Use Python 3.11+ and the local test executables, not the desktop executables.
Each fit starts with Walk only. Register the rest of the same captured library
before measuring all poses, including the ones with residual contacts.
"""

from argparse import ArgumentParser
import json
import os
from pathlib import Path
import shutil
import subprocess

from compare_studio import digest, files_under, read, require


def check_payload(path, identity):
    require(identity["path"] == path.name and identity["bytes"] == path.stat().st_size
            and identity["sha256"] == digest(path), "Damaged capture payload")


def inventory(body):
    files_under(body)
    profile = body / "profile.json"
    require(body.name == digest(profile), "Invalid profile directory")
    check_payload(body / "body.admesh", read(profile)["mesh"])
    library = {}
    for folder in (body / "clips").iterdir():
        manifest = folder / "motion.json"
        require(folder.name == digest(manifest), "Invalid motion directory")
        clip = read(manifest)
        name = clip["clip_id"]
        require(clip["profile_sha256"] == body.name and clip["frames"] > 0
                and name not in library, "Wrong, empty or duplicate motion")
        check_payload(folder / "motion.adclip", clip["poses"])
        library[name] = (folder.name, clip["frames"])
    require("Walk" in library and len(library) >= 2, "Include Walk and another clip")
    return library


def execute(program, env, case, log):
    command = [str(program), "--ignored", "--exact", case, "--nocapture"]
    with log.open("xb") as stream:
        result = subprocess.run(command, env=env, stdout=stream, stderr=subprocess.STDOUT)
    output = log.read_text(encoding="utf-8-sig")
    require(result.returncode == 0 and "test result: ok. 1 passed; 0 failed;" in output,
            f"Expected one successful {case} test. Inspect {log.name}.")
    return output


def run(program, root, body, dress, library):
    home = root / "Home"
    local = home / "Bodies" / body.name
    output = root / "Output"
    clips = local / "clips"
    clips.mkdir(parents=True, exist_ok=False)
    for file in body.iterdir():
        if file.is_file():
            shutil.copyfile(file, local / file.name)
    walk = library["Walk"][0]
    shutil.copytree(body / "clips" / walk, clips / walk)
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("ASSDRIP_")}
    env.update(ASSDRIP_HOME=str(home), ASSDRIP_QA_HASH=body.name,
               ASSDRIP_QA_GARMENT=str(dress), ASSDRIP_QA_OUTPUT=str(output))
    execute(program, env, "studio::wardrobe::tests::dress_workflow", root / "fit.log")
    doc = output / "Wardrobe" / "wardrobe.adwardrobe"
    require(doc.is_file(), "Missing fitted wardrobe")
    for folder, _ in library.values():
        if folder != walk:
            shutil.copytree(body / "clips" / folder, clips / folder)
    require(inventory(local) == library, "Motion library changed before replay")
    env["ASSDRIP_QA_WARDROBES"] = json.dumps([["dress", str(doc)]])
    text = execute(program, env, "studio::interaction_tests::motion_library_contacts",
                   root / "contacts.log")
    rows = {}
    for line in text.splitlines():
        if not line.startswith("MOTION "):
            continue
        row = json.loads(line.removeprefix("MOTION "))
        name = row["clip"]
        require(row["case"] == "dress" and name in library and name not in rows
                and row["faces"] > 0 and len(row["contacts"]) == library[name][1]
                and all(type(v) is int and v >= 0 for v in row["contacts"]),
                "Unexpected or incomplete contact report")
        rows[name] = row
    require(rows.keys() == library.keys(), "Missing contact report")
    return rows


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--body", required=True, type=Path, help="Generated Bodies/<hash> directory")
    parser.add_argument("--dress", required=True, type=Path, help="QA dress used in dress_workflow")
    parser.add_argument("--run", required=True, type=Path, help="New, disposable run directory")
    args = parser.parse_args()
    old, new = args.reference.resolve(strict=True), args.candidate.resolve(strict=True)
    require(old.is_file() and new.is_file() and not old.samefile(new), "Use distinct test programs")
    body, dress = args.body.resolve(strict=True), args.dress.resolve(strict=True)
    root = args.run.resolve()
    require(dress.is_file() and not root.is_relative_to(body), "Invalid input or output location")
    library = inventory(body)
    root.mkdir(exist_ok=False)
    left = run(old, root / "reference", body, dress, library)
    right = run(new, root / "candidate", body, dress, library)
    require(inventory(body) == library, "Source capture changed during replay")
    for name in sorted(library):
        require(left[name] == right[name], f"Different contact report for {name}")
    counts = [n for row in left.values() for n in row["contacts"]]
    print(f"Matched {len(left)} clips and {len(counts)} frames. "
          f"{sum(n > 0 for n in counts)} frames have contacts, "
          f"{sum(counts)} total, {max(counts)} maximum per frame.")


if __name__ == "__main__":
    main()
