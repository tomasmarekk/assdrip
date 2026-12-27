"""Native-editor smoke test for an isolated local Wardrobe export.

Requires the editor's Python plugin and installed MetaHuman content.
Optional measurements cover native preview resizing and a production build.
These probes do not certify rendered fit, masks, skinning or animation.
"""
import json
import math
from pathlib import Path
import re
import traceback
import unreal


ROOT = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())).resolve()
LIB = unreal.EditorAssetLibrary
CHARACTER = "/Game/ReuseCheck/MH_Fresh"
SLOT = "Outfits"
BUILD = "/Game/ReuseCheck/Assembly"


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def dependencies(item):
    registry = unreal.AssetRegistryHelpers.get_asset_registry()
    registry.wait_for_completion()
    options = unreal.AssetRegistryDependencyOptions()
    options.include_hard_package_references = True
    options.include_soft_package_references = True
    pending = [item]
    seen = set()
    while pending:
        path = pending.pop()
        if path in seen:
            continue
        seen.add(path)
        check(LIB.does_asset_exist(path), "Missing dependency " + path)
        refs = registry.get_dependencies(path, options)
        check(refs is not None, "Dependency lookup failed for " + path)
        for ref in refs:
            child = str(ref)
            lower = child.lower()
            check(not lower.startswith(("/script/assdripeditor", "/assdripeditor/")), child)
            if lower.startswith("/game/"):
                pending.append(child)
    check(any(p.rsplit("/", 1)[-1].startswith("OA_") for p in seen), "Missing native Outfit asset")
    return sorted(seen)


def measures(character, configure):
    sub = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)
    check(sub.try_add_object_to_edit(character), "Could not open character")
    try:
        table = {str(c.name): c for c in sub.get_body_constraints(character)}
        names = ("Height", "Chest")
        before = {name: float(table[name].target_measurement) for name in names}
        if configure:
            for name in names:
                c = table[name]
                step = 2 if name == "Height" else 3
                if before[name] + step > c.max_measurement:
                    step = -step
                value = before[name] + step
                check(c.min_measurement <= value <= c.max_measurement, "Out of range")
                c.is_active = True
                c.target_measurement = value
            sub.set_body_constraints(character, list(table.values()))
            sub.commit_body_state(character)
        after = {str(c.name): float(c.target_measurement)
                 for c in sub.get_body_constraints(character) if str(c.name) in names}
        if configure:
            check(all(abs(after[k] - before[k]) > 0.1 for k in names), "Shape did not change")
        return {"before": before, "after": after}
    finally:
        if sub.is_object_added_for_editing(character):
            sub.remove_object_to_edit(character)


def selected(instance):
    return [s.selection.selected_item for s in instance.get_slot_selection_data()
            if str(s.selection.slot_name) == SLOT]


def dimensions(asset):
    # A new, unregistered component has identity transform and no parent,
    # pose driver, inherited bounds or physics proxy. Fixed skel bounds for a
    # ChaosOutfitAsset come from the render position buffers of its LODs.
    component = unreal.ChaosClothComponent()
    component.component_use_fixed_skel_bounds = True
    check(not component.get_editor_property("include_component_location_into_bounds"),
          "The probe would include the component origin")
    component.set_enable_simulation(False)
    component.set_asset(asset)
    try:
        # SetBoundsScale explicitly calls UpdateBounds, even at scale one.
        component.set_bounds_scale(1.0)
        origin, half, radius = unreal.SystemLibrary.get_component_bounds(component)
        spans = [2.0 * float(x) for x in (half.x, half.y, half.z)]
        check(all(math.isfinite(x) and x >= 0 for x in spans) and sorted(spans)[1] > 0
              and math.isfinite(radius) and radius > 0, "Empty or invalid outfit bounds")
        return {"span_cm": spans, "lods": component.get_num_lods(),
                "materials": component.get_num_materials()}
    finally:
        component.set_asset(None)


def overrides(asset):
    dataflow = unreal.get_editor_subsystem(unreal.DataflowScriptingSubsystem)
    info = dataflow.get_dataflow_instance_info(asset)
    return {str(entry.name): str(entry.value) for entry in info.variable_overrides}


def preview(sub, character, item, source):
    # Build() creates fresh objects under the preview collection. The previous
    # generation can survive until GC, so a scan by class alone is ambiguous.
    collection = sub.get_preview_collection(character)
    check(collection, "No preview collection")
    instance = collection.default_instance
    keys = collection.get_item_keys_for_wardrobe_item(item)
    check(len(keys) == 1 and selected(instance) == [keys[0]], "Wrong preview item")

    def outfits():
        return {asset.get_path_name(): asset for asset in unreal.ObjectIterator(unreal.ChaosOutfitAsset)
                if asset.get_outer() == collection}

    previous = set(outfits())
    sub.assemble_for_preview(character=character)
    check(collection.is_built() and instance.is_assembled(), "Native preview did not assemble")
    check(selected(instance) == [keys[0]], "Preview changed the selected outfit")
    fresh = [asset for path, asset in outfits().items() if path not in previous]
    check(len(fresh) == 1, "Expected exactly one newly fitted preview outfit")
    fitted = fresh[0]
    inputs = overrides(fitted)
    check(source.get_path_name() in inputs.get("ResizableOutfit", "")
          and inputs.get("TargetBody") not in (None, "", "None"),
          "Preview did not resize the exported outfit against a target body")
    path = unreal.MetaHumanPaletteItemPath(item_key=keys[0])
    params = {str(p.name): p for p in instance.get_instance_parameters(item_path=path)}
    size = str(params["AutoSelectedSourceSize"].get_name())
    override = params["SourceSizeOverride"].get_string()
    check(size not in ("None", "") and override == "", "Missing or forced source size")
    result = dimensions(fitted)
    check(result["lods"] > 0 and result["materials"] > 0, "No preview LOD or material")
    result["auto_size"] = size
    return result


def same_preview(a, b):
    check(all(a[k] == b[k] for k in ("lods", "materials", "auto_size")),
          "Size, materials or LOD count changed after reapplying")
    check(max(abs(x - y) for x, y in zip(a["span_cm"], b["span_cm"])) < 0.01,
          "Outfit dimensions changed after reapplying")


def inspect_build(sub, reload):
    folder = BUILD + "/MH_Fresh"
    blueprint = folder + "/BP_MH_Fresh"
    check(LIB.load_blueprint_class(blueprint), "No loadable assembled character Blueprint")
    candidates = []
    for path in LIB.list_assets(folder + "/Clothing", recursive=True, include_folder=False):
        mesh = unreal.load_asset(path)
        if mesh and isinstance(mesh, unreal.SkeletalMesh):
            candidates.append(mesh)
    check(len(candidates) == 1, "Expected one baked SkeletalMesh in Clothing")
    mesh = candidates[0]
    package = mesh.get_path_name().split(".")[0]
    if reload:
        # The registry is authoritative for persisted packages in the cold process.
        registry = unreal.AssetRegistryHelpers.get_asset_registry()
        registry.wait_for_completion()
        options = unreal.AssetRegistryDependencyOptions()
        options.include_hard_package_references = True
        options.include_soft_package_references = False
        pending, seen = [blueprint], set()
        while pending:
            p = pending.pop()
            if p in seen:
                continue
            seen.add(p)
            for ref in registry.get_dependencies(p, options) or []:
                if str(ref).startswith(BUILD + "/"):
                    pending.append(str(ref))
        check(package in seen, "The assembled Blueprint has no dependency on the clothing mesh")
    vertices, indices = sub.get_mesh_data_for_conforming(mesh)
    check(len(vertices) > 2 and len(indices) > 0 and len(indices) % 3 == 0
          and min(indices) >= 0 and max(indices) < len(vertices), "Invalid baked mesh")
    spans = []
    for axis in ("x", "y", "z"):
        values = [float(getattr(v, axis)) for v in vertices]
        check(all(math.isfinite(x) for x in values), "Nonfinite baked vertex")
        spans.append(max(values) - min(values))
    check(sorted(spans)[1] > 0, "Collapsed baked mesh")
    return {"status": "PASS", "blueprint": blueprint, "mesh": package,
            "lod0_span_cm": spans, "vertices": len(vertices), "faces": len(indices) // 3}


def production(sub, character):
    # CanBuildMetaHuman requires a rig and high-resolution texture sources.
    # No remote autorigging, texture requests or modifications to the preset.
    if not sub.can_build_meta_human(character=character):
        return {"status": "BLOCKED", "high_resolution_textures": bool(character.has_high_resolution_textures),
                "reason": "can_build_meta_human rejected the edited copy. Check rig and textures."}
    check(not LIB.does_directory_exist(BUILD)
          and not (ROOT / "Content" / "ReuseCheck" / "Assembly").exists(), "Existing build target")
    p = unreal.MetaHumanCharacterEditorBuildParameters()
    p.pipeline_type = unreal.MetaHumanDefaultPipelineType.OPTIMIZED
    p.pipeline_quality = unreal.MetaHumanQualityLevel.MEDIUM
    p.absolute_build_path = BUILD
    p.common_folder_path = BUILD + "/Common"
    p.enable_wardrobe_item_validation = True
    sub.build_meta_human(character=character, params=p)
    # build_meta_human returns void. Require real assets in exactly this tree.
    result = inspect_build(sub, False)
    check(LIB.save_directory(BUILD, only_if_is_dirty=False, recursive=True),
          "Could not persist the assembled test copy")
    return result


def fit_probe(character, item, source, build=False):
    sub = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)
    check(sub.try_add_object_to_edit(character), "Could not open character for preview")
    try:
        result = preview(sub, character, item, source)
        return result, production(sub, character) if build else {"status": "NOT_RUN"}
    finally:
        if sub.is_object_added_for_editing(character):
            sub.remove_object_to_edit(character)


def run(reload):
    check(not (ROOT / "Plugins").exists() and not hasattr(unreal, "AssDripCapture"), "Adapter loaded")
    report = json.loads((ROOT / "wardrobe.json").read_bytes())
    items = report["wardrobe"]
    check(isinstance(items, list) and len(items) == 1, "Expected a single-item export")
    path = items[0]
    check(re.fullmatch(r"/Game/AssDrip/Builds/[a-zA-Z0-9_]+/B_[0-9a-f]{16}/WI_[a-zA-Z0-9_]+", path),
          "Unexpected Wardrobe asset path")
    item = unreal.load_asset(path)
    check(item and item.get_class().get_name() == "MetaHumanWardrobeItem", "No native Wardrobe item")
    result = {"item": path, "dependencies": dependencies(path), "reload": reload}
    mode = (ROOT / "probe-mode.txt").read_text(encoding="utf-8").strip()
    check(mode in ("assignment", "resize", "assembly"), "Unknown probe mode")
    probe = mode != "assignment"
    result["mode"] = mode
    result["assembly"] = {"status": "NOT_RUN"}
    if probe:
        paths = [p for p in result["dependencies"] if p.rsplit("/", 1)[-1].startswith("OA_")]
        check(len(paths) == 1, "Expected one source outfit")
        source = unreal.load_asset(paths[0])
        check(isinstance(source, unreal.ChaosOutfitAsset), "The source is not a Chaos outfit")
        result["source"] = paths[0]
    if reload:
        character = unreal.load_asset(CHARACTER)
    else:
        check(not LIB.does_asset_exist(CHARACTER), "Existing target")
        character = LIB.duplicate_asset("/MetaHumanCharacter/Optional/Presets/Aera", CHARACTER)
    check(character and character.get_path_name().split(".")[0] == CHARACTER, "Wrong character")
    collection = character.internal_collection
    if not reload:
        check(not collection.get_item_keys_for_wardrobe_item(item), "Previously registered item")
        if probe:
            collection.try_add_item_from_wardrobe_item(SLOT, item)
            keys = collection.get_item_keys_for_wardrobe_item(item)
            check(len(keys) == 1, "Outfit registration failed")
            collection.default_instance.set_single_slot_selection(SLOT, keys[0])
            result["before"], _ = fit_probe(character, item, source)
    result["measurements"] = measures(character, not reload)
    collection = character.internal_collection
    if not reload and not probe:
        collection.try_add_item_from_wardrobe_item(SLOT, item)
    matches = collection.get_item_keys_for_wardrobe_item(item)
    check(len(matches) == 1, "The wardrobe item must be registered exactly once")
    key = matches[0]
    instance = collection.default_instance
    if reload:
        prior = json.loads((ROOT / "apply.json").read_bytes())
        check(prior["item"] == path and prior["dependencies"] == result["dependencies"], "Item changed")
        check(all(abs(prior["measurements"]["after"][k] - v) < 0.05
                  for k, v in result["measurements"]["after"].items()), "Measurements changed")
        check(selected(instance) == [key], "Assignment lost after restart")
        check(prior["mode"] == mode, "Probe mode changed")
        if probe:
            result["after"], _ = fit_probe(character, item, source)
            same_preview(prior["after"], result["after"])
            result["assembly"] = prior["assembly"]
            if prior["assembly"]["status"] == "PASS":
                sub = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)
                result["assembly"] = inspect_build(sub, True)
                check(result["assembly"] == prior["assembly"], "Baked clothing changed on reload")
    else:
        if not probe:
            instance.set_single_slot_selection(SLOT, key)
        check(selected(instance) == [key], "Could not select outfit")
        if probe:
            result["after"], _ = fit_probe(character, item, source)
            result["delta_cm"] = [b - a for a, b in zip(result["before"]["span_cm"],
                                                        result["after"]["span_cm"])]
            # A change in centre alone could be explained by rigid translation.
            check(max(map(abs, result["delta_cm"])) > 0.02,
                  "No measurable change of garment dimensions (0.02 cm threshold)")
        instance.set_single_slot_selection(SLOT, unreal.MetaHumanPaletteItemKey())
        check(not selected(instance), "Could not remove outfit")
        instance.set_single_slot_selection(SLOT, key)
        check(selected(instance) == [key], "Could not reapply outfit")
        if probe:
            result["reapplied"], result["assembly"] = fit_probe(character, item, source, mode == "assembly")
            same_preview(result["after"], result["reapplied"])
        check(LIB.save_loaded_asset(character, only_if_is_dirty=False), "Could not save character")
    return result


if Path(__file__).resolve().parent != ROOT or not re.fullmatch("Reuse_[0-9a-f]{12}", ROOT.name):
    raise RuntimeError("Run via Test-WardrobeReuse.ps1 in a fresh test directory")
phase = "reload" if (ROOT / "apply.json").exists() else "apply"
try:
    output = run(phase == "reload")
    with (ROOT / (phase + ".json")).open("x", encoding="utf-8") as file:
        json.dump(output, file, indent=2)
except Exception:
    (ROOT / (phase + ".error")).write_text(traceback.format_exc(), encoding="utf-8")
    raise
