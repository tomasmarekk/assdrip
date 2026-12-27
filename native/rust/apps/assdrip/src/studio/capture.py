"""Private Unreal session launched in a new, data-only copy by the desktop."""
import json
from pathlib import Path
import re
import traceback
import struct
import unreal
import assdrip_bodies as bodies
import assdrip_bridge as bridge

ROOT = bridge._saved().parent.parent.resolve()
SUB = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)
ASSETS = unreal.EditorAssetLibrary
WALK = "/MetaHumanCharacter/Optional/Animation/UEFNAnimPreset/Locomotion/AS_MH_Neutral_Walk_Loop_F"


def texture(target, tex):
    # Creator edits the face in GPU memory. TextureExporterPNG may return true
    # without writing anything when a transient texture has no source art.
    transient = tex.get_path_name().startswith("/Engine/Transient.")
    if transient:
        lib = unreal.RenderingLibrary
        world = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).get_editor_world()
        size = min(2048, tex.blueprint_get_size_x())
        rt = lib.create_render_target2d(world, size, size, unreal.TextureRenderTargetFormat.RTF_RGBA8_SRGB)
        try:
            canvas, dimensions, ctx = lib.begin_draw_canvas_to_render_target(world, rt)
            try:
                zero = unreal.Vector2D(0, 0)
                canvas.draw_texture(tex, zero, dimensions, zero, unreal.Vector2D(1, 1),
                                    unreal.LinearColor(1, 1, 1, 1), unreal.BlendMode.BLEND_OPAQUE, 0, zero)
            finally:
                lib.end_draw_canvas_to_render_target(world, ctx)
            lib.export_render_target(world, rt, str(target.parent), target.name)
        finally:
            lib.release_render_target2d(rt)
    else:
        task = unreal.AssetExportTask()
        task.object = tex
        task.filename = str(target)
        task.automated = True
        task.prompt = False
        task.replace_identical = False
        task.exporter = unreal.TextureExporterPNG()
        unreal.Exporter.run_asset_export_task(task)
    # An async compilation proxy can be a valid, tiny white PNG.
    if not target.is_file() or target.stat().st_size < 128:
        raise RuntimeError("Could not read " + target.stem + " from the preview materials")
    png = target.read_bytes()
    # UE 5.9 can serialize the allocation past the final PNG chunk.
    end = b"\0\0\0\0IEND\xaeB\x60\x82"
    offset = png.find(end)
    if offset < 24 or min(struct.unpack(">II", png[16:24])) < 256:
        target.unlink()
        raise RuntimeError("Could not read " + target.stem + " from the preview materials")
    if offset + len(end) != len(png):
        target.write_bytes(png[:offset + len(end)])
    return transient


def grooming(assembled, flags, warnings):
    # ADG1 is a viewport attachment, separate from the fitted mesh and its rig.
    data = bytearray(b"ADG1" + bytes([flags]))
    for slot, (name, budget) in enumerate((
        ("hair", 18000), ("eyebrows", 3500), ("eyelashes", 1500),
        ("beard", 10000), ("mustache", 3500)
    )):
        group = getattr(assembled, name)
        if not group.binding:
            continue
        try:
            strands = bytes(unreal.AssDripCapture.preview_strands(group.binding, budget))
            if not strands:
                raise RuntimeError("no editable strands on this binding")
            materials = group.override_materials
            material = materials.get("MI_Hair") or next(iter(materials.values()), None)
            pigment = (0.8, 0.25, 0.0)
            if isinstance(material, unreal.MaterialInstanceDynamic):
                pigment = tuple(max(0., min(1., material.get_scalar_parameter_value(key)))
                                for key in ("hairMelanin", "hairRedness", "hairGrey"))
            data.extend(struct.pack("<BIfff", slot, len(strands), *pigment))
            data.extend(strands)
        except Exception as exc:
            warnings.append("Could not preview " + name + " (" + str(exc) + ").")
            unreal.log_warning(traceback.format_exc())
    return data


def appearance(source, key, warnings):
    obj = unreal.load_asset(source["working"])
    if not SUB.try_add_object_to_edit(obj):
        raise RuntimeError("Could not open the preview materials")
    try:
        SUB.assemble_for_preview(character=obj)
        assembled = SUB.get_preview_collection(obj).default_instance.get_existing_assembly_output().get_value()
        face = assembled.face_mesh.get_editor_property("materials")[0].material_interface
        body = assembled.body_mesh.get_editor_property("materials")[0].material_interface
        stage = ROOT / "Saved" / "Preview" / key
        stage.mkdir(parents=True)
        # The sRGB canvas adds display gamma before sRGB storage. Flag each
        # blit independently so direct source PNGs keep their original transfer.
        flags = int(obj.skin_settings.skin.show_top_underwear)
        if texture(stage / "face.png", face.get_texture_parameter_value("Basecolor")):
            flags |= 2
        if texture(stage / "body.png", body.get_texture_parameter_value("Basecolor")):
            flags |= 4
        texture(stage / "mask.png", body.get_texture_parameter_value("Underwear_Mask"))
        (stage / "groom.adg").write_bytes(grooming(assembled, flags, warnings))
    finally:
        SUB.remove_object_to_edit(obj)


def make_profile(request):
    if request["asset"]:
        character = unreal.load_asset(request["asset"])
        if isinstance(character, unreal.SkeletalMesh) and not request["measurements"]:
            profile = Path(bridge.capture_body(request["asset"]))
            skeleton = character.get_editor_property("skeleton")
            bridge._write(profile.with_name("source.json"),
                          dict(origin="SkeletalMesh", mesh=character.get_path_name(),
                               skeleton=skeleton.get_path_name()))
            return profile
        if not isinstance(character, unreal.MetaHumanCharacter):
            raise ValueError("This asset is not an editable MetaHuman Character")
    else:
        name = request["preset"]
        if name not in bodies.presets():
            raise ValueError("Install the MetaHuman Creator core data for this preset")
        character = unreal.load_asset(bodies.PRESETS + name)
    if request["measurements"]:
        root = "/Game/AssDripLab/Custom/" + ROOT.name
        if ASSETS.does_directory_exist(root):
            raise RuntimeError("The customization folder already exists")
        character = ASSETS.duplicate_asset(character.get_path_name(), root + "/MH_" + request["label"])
        if not character or not character.get_path_name().startswith(root + "/") or not SUB.try_add_object_to_edit(character):
            raise RuntimeError("Could not edit the character copy")
        try:
            constraints = {str(k.name): k for k in SUB.get_body_constraints(character)}
            for key, value in request["measurements"].items():
                constraints[key].is_active = True
                constraints[key].target_measurement = float(value)
            SUB.set_body_constraints(character, list(constraints.values()))
            SUB.commit_body_state(character)
        finally:
            SUB.remove_object_to_edit(character)
        bodies._save(character, root)
    elif not request["asset"]:
        return Path(bodies.prepare_preset(request["preset"]))
    return Path(bodies.prepare_character(character))


def capture(request):
    profile = make_profile(request)
    source = json.loads(profile.with_name("source.json").read_bytes())
    warnings = []
    repaired = json.loads(profile.with_name("native.json").read_bytes()).get("recovered_corners", 0)
    if repaired:
        warnings.append("Recovered the tangent basis at %d corners in the local preview. Check the shading." % repaired)
    if source["origin"] == "SkeletalMesh":
        warnings.append("Reference body for fitting and motion. Native export needs a MetaHuman Character.")
    else:
        try:
            appearance(source, bridge._ref(profile)["sha256"], warnings)
        except Exception as e:
            warnings.append("Using neutral preview materials. " + str(e))
            unreal.log_warning(traceback.format_exc())
    try:
        for _ in bridge.capture_sequence(profile.parent.name, request.get("clip") or WALK, "Custom" if request.get("clip") else "Walk"):
            pass
    except Exception as e:
        warnings.append("Motion was not imported. " + str(e))
        unreal.log_warning(traceback.format_exc())
    return dict(hash=bridge._ref(profile)["sha256"], working=source.get("working"),
                measurements=source.get("measurements"), warnings=warnings)


def main():
    request = json.loads((ROOT / "request.json").read_bytes())
    if (not re.fullmatch("Studio_[a-f0-9]{12}", ROOT.name) or ROOT.name != request["workspace"]
            or not (ROOT / (ROOT.name + ".uproject")).is_file() or (ROOT / "response.json").exists()):
        raise RuntimeError("Expected a fresh private studio project")
    script = Path(__file__).resolve()
    match = re.fullmatch(r"capture_(\d+)", script.stem)
    report = script.with_suffix(".json")
    if script.parent != ROOT or not match or report.exists():
        raise RuntimeError("Unexpected capture request")
    # This process owns one private capture. Finish texture builds before sampling the MIDs.
    unreal.SystemLibrary.execute_console_command(None, "Editor.AsyncTextureCompilation 0")
    entry = request["characters"][int(match[1])]
    try:
        response = capture(entry)
    except Exception as exc:
        unreal.log_warning(traceback.format_exc())
        response = dict(error=str(exc))
    response["asset"] = entry["asset"]
    bridge._write(report, response)


main()
