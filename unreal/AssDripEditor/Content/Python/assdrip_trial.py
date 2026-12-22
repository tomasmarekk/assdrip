"""AssDrip editor integration trials. Jobs are inert data and never supply executable paths."""
import hashlib
import json
import math
import msvcrt
import os
from pathlib import Path
import re
import struct
import uuid

import unreal
import assdrip_bridge as bridge


def require(test, message):
    if not test:
        raise ValueError(message)


def validate_keys(obj, required, optional=()):
    require(isinstance(obj, dict) and set(required) <= obj.keys() <= set(required) | set(optional),
            "Missing or unexpected properties")


def _pairs(entries):
    data = dict(entries)
    require(len(data) == len(entries), "Duplicate JSON property")
    return data


def decode(raw):
    require(len(raw) <= 16 << 20, "Oversized JSON")
    def invalid(value):
        raise ValueError("Invalid number")
    return json.loads(raw, object_pairs_hook=_pairs, parse_constant=invalid)


def _read(directory, name, limit):
    file = directory / name
    require(not file.is_symlink() and not file.stat(follow_symlinks=False).st_file_attributes & 0x400 and file.resolve().parent == directory.resolve(),
            "Invalid dependency path")
    with file.open("rb") as stream:
        require(os.path.samestat(os.fstat(stream.fileno()), file.resolve().stat()), "Dependency changed")
        raw = stream.read(limit + 1)
    require(0 < len(raw) <= limit, "File size limit")
    return raw


def _payload(directory, ref, expected, limit):
    validate_keys(ref, ["path", "bytes", "sha256"])
    require(ref["path"] == expected and type(ref["bytes"]) is int and 0 < ref["bytes"] <= limit, "Invalid dependency")
    data = _read(directory, expected, ref["bytes"])
    require(len(data) == ref["bytes"] and hashlib.sha256(data).hexdigest() == ref["sha256"],
            "Dependency hash mismatch for " + expected)
    return data


def _static(data, slots):
    magic, v, f, u, s, bones, k, reserved = struct.unpack_from("<4s7I", data)
    require(magic == b"ADM1" and 3 <= v <= 1000000 and 1 <= f <= 250000 and 1 <= u <= 4
            and s == slots and bones == k == reserved == 0, "Invalid static ADM1")
    require(len(data) == 32 + 28*v + 16*f + 12*f*(7+2*u) + 4, "Incorrect ADM1 size")
    view = memoryview(data)
    end = 32 + 24*v
    for p in struct.iter_unpack("<3d", view[32:end]):
        require(all(abs(x) <= 1000 for x in p), "Invalid vertex")
    for a, b, c, slot in struct.iter_unpack("<4I", view[end:end+16*f]):
        require(max(a,b,c) < v and len({a,b,c}) == 3 and slot < s, "Invalid face")
    start = end+16*f
    end = start+12*f*(7+2*u)
    for t in struct.iter_unpack("<%df" % (7+2*u), view[start:end]):
        require(all(math.isfinite(x) for x in t) and abs(t[6]) == 1
                and all(abs(math.hypot(*axis)-1) <= 1e-4 for axis in (t[:3],t[3:6]))
                and abs(sum(a*b for a,b in zip(t[:3],t[3:6]))) <= 1e-4, "Invalid corner")
    require(not any(view[end:]), "Unexpected static skin data")
    return v, f


def _slug(name):
    require(re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,39}", name), "Invalid asset identifier")
    return name


def _check_body_uv(profile, raw):
    """Compare every UV corner of the native Body with the Full Body tile."""
    source = profile["source_mesh"].split(".")[0]
    require(profile["mask_uv"] == 0 and source.startswith("/Game/AssDripLab/Profiles/")
            and source.endswith("_FullBody"), "Body masks require a paired Full Body capture")
    path = source.removesuffix("_FullBody") + "_Body"
    require(assets.does_asset_exist(path), "No matching Body. Recapture the character to use a mask.")
    standalone = unreal.load_asset(path)
    require(isinstance(standalone, unreal.SkeletalMesh) and
            standalone.get_outermost() not in unreal.EditorLoadingAndSavingUtils.get_dirty_content_packages(),
            "Save the matching Body before checking UVs")
    opts = unreal.GeometryScriptCopyMeshFromAssetOptions()
    opts.apply_build_settings = False
    opts.request_tangents = False
    lod = unreal.GeometryScriptMeshReadLOD()
    lod.lod_index = 0
    lod.lod_type = unreal.GeometryScriptLODType.SOURCE_MODEL
    body, result = unreal.GeometryScript_AssetUtils.copy_mesh_from_skeletal_mesh(
        standalone, unreal.DynamicMesh(), opts, lod)
    require(result == unreal.GeometryScriptOutcomePins.SUCCESS, "Cannot read Body LOD0")
    v, f, u = struct.unpack_from("<3I", raw, 4)
    stride = 4 * (7 + 2 * u)
    start = 32 + 24*v + 16*f
    index = 0
    digest = hashlib.sha256()
    for i in range(f):
        offset = start + i * stride * 3 + 28
        tri = tuple(struct.unpack_from("<2f", raw, offset+j*stride) for j in range(3))
        if not all(1 <= x < 2 and 0 <= y < 1 for x, y in tri):
            continue
        a, b, c, ok = body.get_triangle_u_vs(0, index)
        require(ok and tri == ((a.x, a.y), (b.x, b.y), (c.x, c.y)),
                "Full Body and Body UVs disagree at triangle " + str(index))
        digest.update(struct.pack("<6f", a.x, a.y, b.x, b.y, c.x, c.y))
        index += 1
    require(index > 0 and index == body.get_triangle_count(), "Incomplete Body UV correspondence")
    return dict(body=path, channel=0, tile=1002, matched_triangles=index, uv_sha256=digest.hexdigest())


def _size(folder, job, index, slots):
    source = job["sources"][index]
    validate_keys(source, ["profile", "lods"])
    require(len(source["lods"]) == 1, "The trial expects LOD0")
    root = folder if index == 0 else folder / f"size{index+1:02d}"
    require(root.resolve() == folder.resolve() / root.relative_to(folder), "Invalid size folder")
    prefix = "" if index == 0 else root.name + "/"

    def local(ref, name):
        require(ref["path"] == prefix + name, "Unexpected source size path")
        return {**ref, "path": name}

    ref = local(source["profile"], "profile.json")
    profile = decode(_payload(root, ref, "profile.json", 16 << 20))
    require(profile["origin"] == "ue" and profile["to_d"] == [.01,0,0,0,0,0,.01,0,0,.01,0,0,0,0,0,1],
            "Unsupported capture basis")
    body_bytes = _payload(root, profile["mesh"], "body.admesh", 512 << 20)
    test = local(job["tests"][index], "motion.json")
    clip = decode(_payload(root, test, "motion.json", 16 << 20))
    require(clip["profile_sha256"] == ref["sha256"] and clip["source"] == "ue_sequence", "Wrong motion source")
    poses = _payload(root, clip["poses"], "motion.adclip", 512 << 20)
    require(poses[:4] == b"ADC1" and clip["bones"] == len(profile["bone_table"]), "Incorrect clip")
    lod = local(source["lods"][0], "garment.admesh")
    data = _payload(root, lod, "garment.admesh", 128 << 20)
    counts = _static(data, slots)
    _, current, receipt, body = bridge._current_source(profile["profile_id"])
    require(receipt["profile"] == ref and profile == current, "Profile identity changed")
    mask = _check_body_uv(profile, body_bytes) if "mask" in job else None
    topology = hashlib.sha256(data[32+24*counts[0]:32+24*counts[0]+16*counts[1]]).digest()
    return dict(data=data, counts=counts, body=body, mask=mask, topology=topology,
                skeleton=profile["source_skeleton"], index=index, profile=ref["sha256"],
                name="Source" if len(job["sources"]) == 1 else f"Size{index+1:02d}")


def validate_trial(job_id):
    require(re.fullmatch("[a-f0-9]{32}", job_id), "Invalid job id")
    root = bridge._saved()
    folder = root / "jobs" / job_id
    require(folder.resolve() == root.resolve() / "jobs" / job_id, "Job left its assigned directory")
    raw = _read(folder, "manifest.json", 16 << 20)
    job = decode(raw)
    validate_keys(job, "format job_id build_id garment_slug revision mode origin project_id engine engine_build adapter_major sources tests materials authoring_sha256".split(), ["mask","fabric"])
    require(job["format"] == ("assdrip.job/2" if "fabric" in job else "assdrip.job/1"), "Unsupported fabric job format")
    require(job["mode"] == "parametric" and job["origin"] == "ue"
            and job["job_id"] == job_id and re.fullmatch("B_[0-9a-f]{16}", job["build_id"])
            and re.fullmatch("[0-9a-f]{64}", job["authoring_sha256"])
            and type(job["revision"]) is int and 0 <= job["revision"] <= 2147483647, "Invalid job identity")
    slug = _slug(job["garment_slug"])
    build = job["build_id"]
    probe = bridge.probe()
    require(all(job[k] == probe[k] for k in ("engine", "engine_build", "project_id", "adapter_major")),
            "Job does not match the running project and build")
    require(all(probe["capabilities"][k] in ("available", "proven") for k in
                ("dataflow", "profile", "parametric_wi", "wardrobe")), "Unavailable editor feature")
    require(1 <= len(job["sources"]) == len(job["tests"]) <= 8, "Supply one clip per source size")
    mats = job["materials"]
    require(1 <= len(mats) <= 32 and len({_slug(m["slot"]).lower() for m in mats}) == len(mats), "Bad material slots")
    textures = {}
    for i, mat in enumerate(mats):
        validate_keys(mat, ["slot","color_linear","double_sided","roughness","metallic"], ["base_color","normal_y_plus","orm"])
        require(len(mat["color_linear"]) == 3 and type(mat["double_sided"]) is bool and
                all(type(x) in (float,int) and 0 <= x <= 1 for x in [*mat["color_linear"],mat["roughness"],mat["metallic"]]),
                "Invalid material constants")
        for role in ("base_color","normal_y_plus","orm"):
            if role in mat:
                data = _payload(folder, mat[role], f"m{i}_{role}.png", 32 << 20)
                require(data[:8] == b"\x89PNG\r\n\x1a\n" and all(0 < x <= 2048 for x in struct.unpack_from(">II",data,16)),
                        "Unsupported PNG")
                textures[i,role] = data
    sizes = [_size(folder, job, i, len(mats)) for i in range(len(job["sources"]))]
    first = sizes[0]
    require(len({s["body"].get_path_name().lower() for s in sizes}) == len(sizes), "Duplicate Full Body")
    require(all(s["skeleton"] == first["skeleton"] and s["counts"] == first["counts"]
                and s["topology"] == first["topology"] for s in sizes), "Incompatible size or skeleton")
    if "fabric" in job:
        weights = _payload(folder, job["fabric"], "movement.bin", 1000000)
        require(len(weights) == first["counts"][0] and 0 in weights and any(weights),
                "Expected one fabric value per vertex, with both anchored and moving points")
        for size in sizes:
            size["movement"] = weights
    mask_info = None
    if "mask" in job:
        require(probe["capabilities"]["mask"] in ("available", "proven"), "Body masks unavailable")
        png = _payload(folder, job["mask"], "body-mask.png", 4 << 20)
        require(png[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack_from(">IIBB",png,16) == (1024,1024,8,0),
                "Expected a 1024x1024 grayscale body mask")
        mask_info = first["mask"]
        require(all(s["mask"]["uv_sha256"] == mask_info["uv_sha256"] for s in sizes), "Incompatible mask UVs")
        textures["Body","mask"] = png
    return dict(job=job, folder=folder, manifest_sha256=hashlib.sha256(raw).hexdigest(), sizes=sizes,
                textures=textures, mask_info=mask_info, counts=first["counts"], dest=f"/Game/AssDrip/Builds/{slug}/{build}")


assets = unreal.EditorAssetLibrary
edit = unreal.MaterialEditingLibrary


def _save(trial, asset, kind):
    require(asset and asset.get_path_name().startswith(trial["dest"] + "/"), "Unexpected output path")
    path = asset.get_path_name()
    require(assets.save_loaded_asset(asset, only_if_is_dirty=False), "Failed to save " + path)
    trial["journal"]["assets"].append(dict(kind=kind, object_path=path))
    bridge._write(trial["record"], trial["journal"])
    return asset


def _texture(trial, index, role):
    name = f"T_{index}_{role}"
    file = trial["record"].parent / (name + ".png")
    with file.open("xb") as f:
        f.write(trial["textures"][index,role])
    task = unreal.AssetImportTask()
    for key, value in dict(filename=str(file), destination_path=trial["dest"], automated=True,
                           replace_existing=False, save=False).items():
        task.set_editor_property(key, value)
    unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
    results = task.get_objects()
    require(len(results) == 1 and isinstance(results[0], unreal.Texture2D), "Failed to import " + name)
    texture = results[0]
    if role == "normal_y_plus":
        texture.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_NORMALMAP)
        texture.set_editor_property("flip_green_channel", True)
    elif role in ("orm", "mask"):
        texture.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_MASKS)
    else:
        texture.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_DEFAULT)
    texture.set_editor_property("srgb", role == "base_color")
    return _save(trial, texture, "T")


def _material(trial, i, spec):
    tools = unreal.AssetToolsHelpers.get_asset_tools()
    mat = tools.create_asset("M_" + spec["slot"], trial["dest"], unreal.Material, unreal.MaterialFactoryNew())
    require(mat is not None, "Failed to create material")
    mat.set_editor_property("two_sided", spec["double_sided"])
    def node(cls,x,y):
        return edit.create_material_expression(mat, cls, x, y)
    def wire(src, channel, prop):
        require(edit.connect_material_property(src, channel, prop), "Material binding failed")
    def sample(role,y,kind):
        texture = _texture(trial, i, role)
        expr = node(unreal.MaterialExpressionTextureSample, -740, y)
        expr.set_editor_property("texture", texture)
        expr.set_editor_property("sampler_type", kind)
        return expr
    prop = unreal.MaterialProperty
    kind = unreal.MaterialSamplerType
    color = node(unreal.MaterialExpressionConstant3Vector,-740,-380)
    color.set_editor_property("constant", unreal.LinearColor(*spec["color_linear"],1.0))
    if "base_color" in spec:
        base = sample("base_color",-200,kind.SAMPLERTYPE_COLOR)
        mult = node(unreal.MaterialExpressionMultiply,-310,-210)
        require(edit.connect_material_expressions(color,"",mult,"A") and
                edit.connect_material_expressions(base,"RGB",mult,"B"), "Base color binding failed")
        color = mult
    wire(color,"",prop.MP_BASE_COLOR)
    if "normal_y_plus" in spec:
        normal = sample("normal_y_plus",180,kind.SAMPLERTYPE_NORMAL)
        wire(normal,"RGB",prop.MP_NORMAL)
    if "orm" in spec:
        orm = sample("orm",550,kind.SAMPLERTYPE_MASKS)
        wire(orm,"R",prop.MP_AMBIENT_OCCLUSION)
        wire(orm,"G",prop.MP_ROUGHNESS)
        wire(orm,"B",prop.MP_METALLIC)
    else:
        for y,key,p in [(180,"roughness",prop.MP_ROUGHNESS),(330,"metallic",prop.MP_METALLIC)]:
            expr = node(unreal.MaterialExpressionConstant,-320,y)
            expr.set_editor_property("r",spec[key])
            wire(expr,"",p)
    edit.recompile_material(mat)
    return _save(trial,mat,"MAT")


def _split_points(size):
    # A UV or tangent split often duplicates a complete strip of positions.
    # Restrict seam reconstruction to a separate simulation source.
    points = set()
    # The native resize and weight solve also operate on the pinned area.
    for i in range(len(size["movement"])):
        p = struct.unpack_from("<3d", size["data"], 32 + 24*i)
        if p in points:
            return True
        points.add(p)
    return False


def create_static(trial, size, materials):
    job = trial["job"]
    slots = [m["slot"] for m in job["materials"]]
    index = size["index"]
    result = unreal.AssDripCapture.create_static_garment(size["data"],job["garment_slug"],job["build_id"],slots,materials,index)
    require(not result, result)
    suffix = f"_{index+1:02d}" if index else ""
    mesh = unreal.load_asset(trial["dest"] + "/SM_" + job["garment_slug"] + suffix)
    _save(trial,mesh,"SM")
    if "movement" in size and _split_points(size):
        result = unreal.AssDripCapture.create_static_garment(
            size["data"], job["garment_slug"], job["build_id"], slots, materials, index, True)
        require(not result, result)
        surface = unreal.load_asset(trial["dest"] + "/SM_Drape_" + job["garment_slug"] + suffix)
        size["surface"] = _save(trial, surface, "OTHER")
    return mesh


def begin_trial(job_id):
    """Lock a new build, re-read its capture and verify every reference before writing Content."""
    root = bridge._saved()
    lease = (root / "trial.lock").open("a+b")
    try:
        lease.seek(0)
        msvcrt.locking(lease.fileno(), msvcrt.LK_NBLCK, 1)
        trial = validate_trial(job_id)
        job = trial["job"]
        record = root / "Trials" / job["build_id"] / "journal.json"
        if record.exists():
            previous = decode(record.read_bytes())
            require(previous["manifest_sha256"] == trial["manifest_sha256"], "AD_JOB_CONFLICT")
            raise RuntimeError("Build already recorded. Inspect the existing journal before recovery.")
        require(not assets.does_directory_exist(trial["dest"]), "Build folder already exists")
        record.parent.mkdir(parents=True,exist_ok=False)
        journal = dict(job_id=job_id,build_id=job["build_id"],project_id=job["project_id"],
                       manifest_sha256=trial["manifest_sha256"],state="pending",assets=[])
        bridge._write(record,journal)
        trial.update(record=record,journal=journal,lease=lease)
        return trial
    except Exception:
        lease.close()
        raise


def close_trial(trial, state, message=""):
    try:
        trial["journal"].update(state=state,detail=message)
        bridge._write(trial["record"],trial["journal"])
    finally:
        trial["lease"].close()


def _flow():
    return unreal.get_editor_subsystem(unreal.DataflowScriptingSubsystem)


def cloth_graph(trial, size):
    df = _flow()
    slug = trial["job"]["garment_slug"]
    asset = df.create_asset_with_dataflow(unreal.ChaosClothAsset, trial["dest"] + "/CA_" + slug + "_" + size["name"],
                                         "/ChaosClothAsset/DF_EmptyClothAssetTemplate.DF_EmptyClothAssetTemplate")
    require(asset is not None, "Failed to create cloth graph")
    size["cloth"] = asset
    graph = df.get_dataflow_from_asset(asset)
    terminal = df.get_graph_info(graph,"").nodes[0].path
    fabric = "movement" in size
    separate = "surface" in size
    steps = [("StaticMeshImportNode_v2", "ImportGarment", {
        "StaticMesh": size["static"].get_path_name(), "bImportSimMesh":str(fabric and not separate), "bImportRenderMesh":"True"})]
    if fabric:
        path = unreal.AssDripCapture.create_fabric_collider(asset, size["body"], size["static"], size["movement"])
        require(path.startswith(trial["dest"] + "/PH_"), "Could not build fabric collision. " + path)
        collider = _save(trial, unreal.load_asset(path), "OTHER")
        size["collider"] = path
        if separate:
            steps.append(("MergeClothCollectionsNode_v2", "MergeSurface", {}))
        steps.extend([
            ("DeleteElementNode", "SimulationRegion", {}),
            ("WeightMapNode", "Travel", {"OutputName":'(StringValue="MaxDistance")', "MapOverrideType":"ReplaceAll"}),
        ])
    steps.append(("TransferSkinWeightsNode", "ProjectWeights", {
        "TargetMeshType":"All" if fabric else "Render", "RenderMeshSourceType":"SkeletalMesh",
        "SkeletalMesh":size["body"].get_path_name(), "TransferMethod":"ClosestPointOnSurface", "MaxNumInfluences":"Eight"}))
    if fabric:
        steps.extend([
            ("SetPhysicsAssetNode", "Collision", {"PhysicsAsset":collider.get_path_name()}),
            ("SimulationDefaultConfigNode", "FabricConfig", {}),
            ("SimulationMaxDistanceConfigNode", "Constraint", {"MaxDistance":'(Low=0,High=10.5,WeightMap="MaxDistance")'}),
            ("SimulationAnimDriveConfigNode", "Drape", {
                "AnimDriveStiffness":'(Low=0.64,High=0.44,WeightMap="MaxDistance")',
                "AnimDriveDamping":'(Low=0.58,High=0.49,WeightMap="MaxDistance")'}),
            ("ProxyDeformerNode_v3", "Mapping", {}),
            ("WeightMapNode", "Attachment", {"MeshTarget":"Render", "MapOverrideType":"ReplaceAll",
                                             "OutputName":'(StringValue="RenderDeformerSkinningBlend")'}),
        ])
    previous = None
    for i, (kind, name, properties) in enumerate(steps):
        node = df.add_node(graph, "", "FChaosClothAsset" + kind, name, unreal.Vector2D(420 * (i - len(steps)), 0))
        if properties:
            df.set_node_properties(graph, node.path, properties)
        if name == "MergeSurface":
            # Use two native imports so the displayed source keeps its original corners.
            sim = df.add_node(graph, "", "FChaosClothAssetStaticMeshImportNode_v2", "Seams",
                              unreal.Vector2D(-420 * len(steps), 350))
            df.set_node_properties(graph, sim.path, {"StaticMesh":size["surface"].get_path_name(),
                                                     "bImportSimMesh":"True","bImportRenderMesh":"False"})
            df.add_link(graph, sim.path + ".Collection", node.path + ".Collections[0]")
            df.add_link(graph, previous, node.path + ".Collections[1]")
        elif previous:
            df.add_link(graph, previous, node.path + ".Collection")
        previous = node.path + ".Collection"
    df.add_link(graph, previous, terminal + ".CollectionLods[0]")
    df.set_dataflow_terminal(asset,terminal)
    if fabric:
        reason = unreal.AssDripCapture.bind_fabric(asset, size["static"], size["movement"])
        require(not reason, reason)
        links = unreal.AssDripCapture.fabric_seams(asset)
        require(links.startswith("["), links)
        pairs = json.loads(links)
        if pairs:
            # Use UE constraints rather than stitching triangles into the
            # source mesh. Extra faces can break the native weight transfer.
            spring = df.add_node(graph, "", "FChaosClothAssetSimulationClothVertexSpringConfigNode",
                                 "PanelSeams", unreal.Vector2D(-840, 350)).path
            df.remove_link(graph, "Drape.Collection", "Mapping.Collection")
            df.add_link(graph, "Drape.Collection", spring + ".Collection")
            df.add_link(graph, spring + ".Collection", "Mapping.Collection")
            df.set_node_properties(graph, spring, {
                "ConstraintVertices":"(" + ",".join(f"(X={a},Y={b})" for a,b,_ in pairs) + ")",
                "RestLengths":"(" + ",".join(str(d) for _,_,d in pairs) + ")",
                "VertexSpringExtensionStiffness":"(X=55,Y=55)",
                "VertexSpringCompressionStiffness":"(X=1,Y=1)",
                "VertexSpringDamping":"(X=0.5,Y=0.5)"})
            # With more links per fold, use soft tension and little resistance
            # to compression. The hem can travel across the stride while the springs keep
            # its top attached. Independently pinned cords retain their limits.
            df.set_node_properties(graph, "Constraint", {
                "MaxDistance":'(Low=0,High=55,WeightMap="MaxDistance")'})
            df.set_node_properties(graph, "Drape", {
                "AnimDriveStiffness":'(Low=0.49,High=0.30,WeightMap="MaxDistance")',
                "AnimDriveDamping":'(Low=0.50,High=0.50,WeightMap="MaxDistance")'})
            unreal.log(f"AssDrip created {len(pairs)} panel springs for {asset.get_name()}")
    return graph


def fabric_stats(asset):
    stats = unreal.AssDripCapture.inspect_fabric(asset)
    match = re.fullmatch(r"sim=(\d+) pinned=(\d+) moving=(\d+) render=(\d+) bodies=(\d+)", stats)
    require(match, "Missing simulation in " + asset.get_name() + "  " + stats)
    sim, pinned, moving, render, bodies = map(int, match.groups())
    require(0 < pinned < sim and 0 < moving < render and bodies > 0,
            "Incomplete fabric binding in " + asset.get_name() + "  " + stats)
    return stats


def evaluate(trial, asset, kind):
    require(unreal.DataflowBlueprintLibrary.regenerate_asset_from_dataflow(asset,False),
            "Dataflow failed to build " + asset.get_name())
    stats = unreal.AssDripCapture.inspect_render_data(asset)
    require(re.fullmatch(r"lods=[1-9]\d* vertices=[1-9]\d* triangles=[1-9]\d* sections=[1-9]\d* bones=[1-9]\d*",stats),
            "Missing built data for " + asset.get_name() + "  " + stats)
    if "fabric" in trial["job"]:
        trial["journal"][kind + "_fabric"] = fabric_stats(asset)
    trial["journal"][kind] = stats
    _save(trial,asset,kind)
    return stats

def outfit_graph(trial):
    df = _flow()
    slug = trial["job"]["garment_slug"]
    asset = df.create_asset_with_dataflow(unreal.ChaosOutfitAsset,trial["dest"]+"/OA_"+slug,
                                         "/ChaosOutfitAsset/MakeResizableOutfitTemplate.MakeResizableOutfitTemplate")
    require(asset is not None, "Failed to create outfit")
    trial["outfit"] = asset
    value = "(" + ",".join(
        '(SourceAsset=' + s["cloth"].get_path_name() + ',SizeName="' + s["name"] + '",SourceBodyParts=(' +
        s["body"].get_path_name() + '),NumResizingInterpolationPoints=1500)' for s in trial["sizes"]) + ")"
    df.set_variable_override(asset,"SizedOutfitSource",value)
    info = df.get_dataflow_instance_info(asset)
    overrides = {v.name:v.value for v in info.variable_overrides}
    stored = overrides.get("SizedOutfitSource","")
    for s in trial["sizes"]:
        require(s["cloth"].get_path_name() in stored and s["body"].get_path_name() in stored,
                "The outfit did not retain the selected cloth and Full Body")
    return stored

def _build_outfit(trial):
    # Loading the installed resize template can dirty its package during UE's
    # version upgrade. Do not mix this synchronous operation with an existing edit.
    editor = unreal.EditorLoadingAndSavingUtils
    name = "/ChaosOutfitAsset/MakeResizableOutfitTemplate"
    def changes():
        return [p for p in editor.get_dirty_content_packages() if p.get_name() == name]
    require(not changes(), "Save or discard your pending outfit template changes before building")
    try:
        outfit_graph(trial)
        evaluate(trial, trial["outfit"], "OA")
    finally:
        changed = changes()
        if changed:
            ok, reason = editor.reload_packages(changed, unreal.ReloadPackagesInteractionMode.ASSUME_POSITIVE)
            require(ok and not changes(), "Unable to reset the loaded engine template. " + str(reason))


def wardrobe(trial):
    name = "WI_" + trial["job"]["garment_slug"]
    item = unreal.AssetToolsHelpers.get_asset_tools().create_asset(
        name,trial["dest"],unreal.MetaHumanWardrobeItem,unreal.MetaHumanWardrobeItemFactory())
    require(item is not None, "Could not create wardrobe item")
    trial["wardrobe"] = item
    ref = unreal.EditorOnlyAssetReference()
    ref.set_editor_property("asset",trial["outfit"])
    item.set_editor_property("principal_asset",ref)
    item.set_pipeline_from_class(unreal.MetaHumanOutfitPipeline)
    require(item.get_editor_property("principal_asset").load_synchronous() == trial["outfit"],
            "Wardrobe principal asset mismatch")
    require(isinstance(item.get_pipeline(),unreal.MetaHumanOutfitPipeline), "Missing outfit pipeline")
    if trial["mask_info"]:
        editor = item.get_pipeline().get_editor_property("editor_pipeline")
        require(isinstance(editor,unreal.MetaHumanOutfitEditorPipeline), "Missing mask pipeline")
        mask = _texture(trial, "Body", "mask")
        require(not mask.get_editor_property("srgb"), "Body mask is not linear")
        face_map = unreal.HiddenFaceMapTexture()
        face_map.set_editor_property("texture", mask)
        editor.set_editor_property("body_hidden_face_map_texture", face_map)
        require(editor.get_editor_property("body_hidden_face_map_texture").get_editor_property("texture") == mask,
                "Body mask binding failed")
        trial["mask_info"]["texture"] = mask.get_path_name()
    return _save(trial,item,"WI")


def stage_result(trial):
    job = trial["job"]
    item = trial["wardrobe"]
    pipeline = item.get_pipeline()
    editor = pipeline.get_editor_property("editor_pipeline")
    require(isinstance(editor,unreal.MetaHumanOutfitEditorPipeline),"Missing editor pipeline")
    for a in trial["journal"]["assets"]:
        if a["kind"] == "MAT":
            require(assets.save_loaded_asset(unreal.load_asset(a["object_path"]),only_if_is_dirty=False),
                    "Failed to commit material usage flags")
    options = unreal.AssetRegistryDependencyOptions(include_soft_package_references=True,
                                                      include_hard_package_references=True)
    reg = unreal.AssetRegistryHelpers.get_asset_registry()
    # Package notifications normally reach the registry on the next editor tick.
    # This command creates and verifies all assets on the same tick.
    content = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_content_dir()))
    paths = [str(content / (a["object_path"].split(".")[0].removeprefix("/Game/") + ".uasset"))
             for a in trial["journal"]["assets"]]
    require(all(Path(file).is_file() for file in paths), "One or more native packages did not save")
    reg.scan_files_synchronous(paths, force_rescan=True)
    links = {}
    packages = {}
    for a in trial["journal"]["assets"]:
        package = a["object_path"].split(".")[0]
        packages[a["kind"]] = package
        deps = reg.get_dependencies(package, options)
        require(deps is not None, "Asset registry did not index " + package)
        links[package] = sorted(str(x) for x in deps)
    require(packages["OA"] in links[packages["WI"]], "Missing native outfit dependency")
    sources = []
    for s in trial["sizes"]:
        ca = s["cloth"].get_path_name().split(".")[0]
        sm = s["static"].get_path_name().split(".")[0]
        body = s["body"].get_path_name().split(".")[0]
        require(ca in links[packages["OA"]] and sm in links[ca] and body in links[ca],
                "Missing native dependency for " + s["name"])
        sources.append(dict(name=s["name"], profile_sha256=s["profile"], cloth=ca, source=sm,
                            body=body, render=s["render"], mask=s["mask"]))
        if "movement" in s:
            require(s["collider"].split(".")[0] in links[ca], "Missing collision asset for " + s["name"])
            sources[-1].update(fabric=fabric_stats(s["cloth"]), collider=s["collider"])
            if "surface" in s:
                path = s["surface"].get_path_name().split(".")[0]
                require(path in links[ca], "Missing simulation surface")
                sources[-1]["surface"] = path
    if trial["mask_info"]:
        mask_package = trial["mask_info"]["texture"].split(".")[0]
        require(mask_package in links[packages["WI"]], "Wardrobe item did not retain the body mask")
    require(not any(dep.startswith("/Script/AssDrip") or dep.startswith("/AssDripEditor/") for deps in links.values() for dep in deps),
            "Native asset depends on the bridge")
    summary = dict(source_vertices=trial["counts"][0],source_triangles=trial["counts"][1],
                   cloth=trial["journal"]["CA"],outfit=trial["journal"]["OA"],
                   pipeline=pipeline.get_class().get_name(),editor_pipeline=editor.get_class().get_name(),
                   links=links, body_mask=trial["mask_info"], sources=sources)
    if "fabric" in trial["job"]:
        summary.update(outfit_fabric=fabric_stats(trial["outfit"]), movement_sha256=trial["job"]["fabric"]["sha256"])
    return _result(trial,"staged",summary,"AD_REVIEW","Check the transferred weights, garment fit, resize, assembly and independent reuse.")


def _result(trial, state, summary, code, message):
    job = trial["job"]
    evidence = trial["folder"] / "build.json"
    output = trial["folder"] / "result.json"
    require(not output.exists() and not evidence.exists(), "Build report already present")
    bridge._write(evidence,summary)
    result = {k:job[k] for k in ("job_id","build_id","garment_slug","revision","mode","project_id","engine","engine_build","origin")}
    checks = dict.fromkeys("asset_reload wear_remove assembly motion materials weights resize".split(),"not_run")
    checks.update(profile_match="pass",mask="not_run" if "mask" in job else "not_applicable",lod="not_applicable")
    result.update(format="assdrip.result/1",manifest_sha256=trial["manifest_sha256"],adapter_version="1.3.6",
                  status=state,checks=checks,assets=trial["journal"]["assets"],evidence=[bridge._ref(evidence)],
                  issues=[dict(code=code,severity="error" if state=="failed" else "warning",message=message[:500])])
    bridge._write(output,result)
    close_trial(trial,state,message)
    return str(output)


def load_assdrip_job(job_id):
    """Build a single preflighted trial in a paired editor copy. No release certification."""
    require(re.fullmatch("[a-f0-9]{32}",job_id),"Invalid job id")
    folder = bridge._saved() / "jobs" / job_id
    report = folder / "result.json"
    if report.exists():
        checked = validate_trial(job_id)
        result = decode(_read(folder,"result.json",16 << 20))
        require(result["manifest_sha256"] == checked["manifest_sha256"] and result["job_id"] == job_id,
                "AD_JOB_CONFLICT")
        require(all(a["object_path"].startswith(checked["dest"]+"/") and assets.does_asset_exist(a["object_path"])
                    for a in result["assets"]),"Stale output. One or more assets are missing.")
        return str(report)
    trial = begin_trial(job_id)
    try:
        materials = [_material(trial,i,spec) for i,spec in enumerate(trial["job"]["materials"])]
        for size in trial["sizes"]:
            size["static"] = create_static(trial,size,materials)
            cloth_graph(trial,size)
            size["render"] = evaluate(trial,size["cloth"],"CA")
        _build_outfit(trial)
        wardrobe(trial)
        return stage_result(trial)
    except Exception as exc:
        if not trial["lease"].closed:
            try:
                _result(trial,"failed",dict(error=str(exc)), "AD_NATIVE_BUILD",str(exc) or "Build failed")
            finally:
                trial["lease"].close()
        raise
