"""Build native wardrobe packages and an editable character copy in a managed studio."""
from pathlib import Path
import json
import re
import traceback
import unreal
import assdrip_bridge as bridge
import assdrip_trial as trial

root = bridge._saved().parent.parent.resolve()
assets = unreal.EditorAssetLibrary
registry = unreal.AssetRegistryHelpers.get_asset_registry()


def package(obj):
    return obj.get_path_name().split(".")[0]


def dependencies(items):
    content = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_content_dir()))
    paths = [str(content / (key.removeprefix("/Game/") + ".uasset")) for key in items]
    registry.scan_files_synchronous(paths, force_rescan=True)
    opts = unreal.AssetRegistryDependencyOptions(include_soft_package_references=True,
                                                include_hard_package_references=True)
    pending = list(items)
    packages = set()
    while pending:
        asset = pending.pop()
        if asset in packages:
            continue
        packages.add(asset)
        deps = registry.get_dependencies(asset, opts)
        if deps is None:
            raise RuntimeError("Could not read dependencies for " + asset)
        for link in deps:
            target = str(link)
            if target.lower().startswith(("/assdripeditor/", "/script/assdrip")):
                raise RuntimeError("A package still depends on AssDripEditor")
            if target.startswith("/Game/"):
                pending.append(target)
    return sorted(packages)


def dress(source, target, items, chosen):
    if assets.does_asset_exist(target):
        raise RuntimeError("The character destination already exists")
    character = assets.duplicate_asset(source, target)
    if not character or package(character) != target:
        raise RuntimeError("Failed to duplicate the working character")
    collection = character.internal_collection
    keys = []
    for item in items:
        collection.try_add_item_from_wardrobe_item("Outfits", item)
        matches = collection.get_item_keys_for_wardrobe_item(item)
        if len(matches) != 1:
            raise RuntimeError("Could not register " + item.get_name() + " in Outfits")
        keys.append(matches[0])
    if chosen is not None:
        collection.default_instance.set_single_slot_selection("Outfits", keys[chosen])
        selected = [d.selection.selected_item.to_asset_name_string()
                    for d in collection.default_instance.get_slot_selection_data()
                    if str(d.selection.slot_name) == "Outfits"]
        if selected != [keys[chosen].to_asset_name_string()]:
            raise RuntimeError("The selected default outfit was not retained")
    if not assets.save_loaded_asset(character, only_if_is_dirty=False):
        raise RuntimeError("Failed to save the dressed character")
    return package(character)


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
