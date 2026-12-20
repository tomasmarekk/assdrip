"""Build native wardrobe packages and an editable character copy in a managed studio."""
from pathlib import Path
import json
import re
import traceback
import unreal
import assdrip_bridge as bridge
import assdrip_trial as trial

root = bridge._saved().parent.parent.resolve()


def export(request):
    if not re.fullmatch("Studio_[a-f0-9]{12}", root.name) or root.name != request["studio"]:
        raise RuntimeError("Expected the paired private workspace")
    working = request["working"]
    if not working.startswith("/Game/AssDripLab/Profiles/") or not isinstance(unreal.load_asset(working), unreal.MetaHumanCharacter):
        raise RuntimeError("Working character is unavailable")
    build = request["id"]
    if not re.fullmatch("[a-f0-9]{32}", build):
        raise RuntimeError("Invalid export ID")
    items = []
    for job in request["jobs"]:
        result = json.loads(Path(trial.load_assdrip_job(job)).read_bytes())
        if result["status"] != "staged":
            raise RuntimeError("Check the Unreal build report for " + job)
        entry, = [a for a in result["assets"] if a["kind"] == "WI"]
        item = unreal.load_asset(entry["object_path"])
        if not isinstance(item, unreal.MetaHumanWardrobeItem):
            raise RuntimeError("Missing Wardrobe Item for " + job)
        items.append(item)
    base = "/Game/AssDrip/Characters/C_" + build[:16] + "/MH_"
    characters = [dress(working, base + request["name"], items, request["active"])]
    for i, peer in enumerate(request["additional"], 1):
        source = peer["working"]
        if (not source.startswith("/Game/AssDripLab/Profiles/") or
                not isinstance(unreal.load_asset(source), unreal.MetaHumanCharacter)):
            raise RuntimeError("The additional character is unavailable")
        # Source names can repeat in different game folders.
        target = base + "Shared_%d_" % i + peer["name"]
        characters.append(dress(source, target, items, request["active"]))
    if request.get("second"):
        preset = request["second"]
        if not re.fullmatch("[A-Za-z0-9_-]+", preset):
            raise RuntimeError("Invalid additional preset")
        characters.append(dress("/MetaHumanCharacter/Optional/Presets/" + preset,
                                base + "Alternate_" + preset, items, request["active"]))
    wardrobe = [package(item) for item in items]
    return dict(characters=characters, wardrobe=wardrobe, active=request["active"],
                packages=dependencies(characters + wardrobe))


def run():
    script = Path(__file__).resolve()
    if script.parent != root or not re.fullmatch("publish_[a-f0-9]{32}", script.stem):
        raise RuntimeError("Unexpected export location")
    request = json.loads(script.with_suffix(".json").read_bytes())
    report = script.with_suffix(".result.json")
    if report.exists() or script.stem != "publish_" + request["id"]:
        raise RuntimeError("Duplicate or mismatched export")
    try:
        info = export(request)
    except Exception as exc:
        unreal.log_warning(traceback.format_exc())
        info = dict(error=str(exc))
    bridge._write(report, info)


run()
