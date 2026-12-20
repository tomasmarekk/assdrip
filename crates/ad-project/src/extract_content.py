"""Read garment source meshes through Geometry Script in the private index project."""
import math
import traceback


def mesh_source(seed, types):
    # Never mistake an outfit's sizing body or weight-transfer target for clothing.
    if types.get(seed) in ("StaticMesh", "SkeletalMesh"):
        return seed
    deps = unreal.AssetRegistryDependencyOptions(include_soft_package_references=True,
                                                include_hard_package_references=True)
    pending = [seed]
    visited, found = set(), set()
    while pending:
        path = pending.pop()
        if path in visited:
            continue
        visited.add(path)
        for ref in registry.get_dependencies(path, deps) or []:
            target = str(ref)
            kind = types.get(target)
            if kind == "StaticMesh" or (kind == "SkeletalMesh" and types[path] == "MetaHumanWardrobeItem"):
                found.add(target)
            elif kind in ("ChaosOutfitAsset", "ChaosClothAsset"):
                pending.append(target)
    if len(found) != 1:
        if found:
            raise ValueError("Multiple source meshes. Choose one under Meshes. " + ", ".join(sorted(found)[:5]))
        raise ValueError("No editable source mesh in this outfit. Choose a separate garment mesh.")
    return found.pop()


def appearance(material):
    # Read explicit base parameters only. Avoid loading default preview
    # textures from an unrelated shader or picking a detail/normal map.
    if isinstance(material, unreal.MaterialInstanceConstant):
        result = [None, None]
        for i, key in enumerate(("vector_parameter_values", "texture_parameter_values")):
            for param in material.get_editor_property(key):
                info = param.get_editor_property("parameter_info")
                name = str(info.get_editor_property("name")).lower().replace("_", "").replace(" ", "")
                if name in ("diffusecolor", "basecolor", "albedo", "basecolortexture",
                            "diffusetexture", "basecolormap", "diffusecolormap", "diffuse"):
                    result[i] = param.get_editor_property("parameter_value")
                    break
        return result
    if isinstance(material, unreal.Material):
        getter = getattr(unreal.MaterialEditingLibrary, "get_material_property_input_node", None)
        if getter:
            expr = getter(material, unreal.MaterialProperty.MP_BASE_COLOR)
            if isinstance(expr, unreal.MaterialExpressionConstant3Vector):
                return expr.get_editor_property("constant"), None
            if isinstance(expr, unreal.MaterialExpressionVectorParameter):
                return expr.get_editor_property("default_value"), None
            if isinstance(expr, unreal.MaterialExpressionTextureSample):
                return None, expr.get_editor_property("texture")
    return None, None


def write_base(tex, target):
    if not isinstance(tex, unreal.Texture2D) or not tex.get_path_name().startswith("/Game/"):
        return False
    task = unreal.AssetExportTask()
    task.object = tex
    task.filename = str(target)
    task.prompt = False
    task.automated = True
    task.replace_identical = False
    task.exporter = unreal.TextureExporterPNG()
    return unreal.Exporter.run_asset_export_task(task) and target.is_file() and target.stat().st_size > 0


def write_materials(materials, folder):
    neutrals = []
    with (folder / "garment.mtl").open("x", encoding="utf-8") as mtl:
        for index, material in enumerate(materials or [None]):
            target = folder / ("base%d.png" % index)
            rgb, mapped = None, False
            try:
                tint, tex = appearance(material)
                if tint:
                    rgb = (tint.r, tint.g, tint.b)
                if tex:
                    mapped = write_base(tex, target)
                    if mapped and not rgb:
                        rgb = (1, 1, 1)
            except Exception:
                unreal.log_warning(traceback.format_exc())
            if not rgb or not all(math.isfinite(v) and 0 <= v <= 1 for v in rgb):
                neutrals.append(index)
                rgb = (0.28, 0.32, 0.38)
            mtl.write("newmtl Fabric%d\nKd %.8g %.8g %.8g\n" % (index, *rgb))
            if mapped:
                mtl.write("map_Kd %s\n" % target.name)
    return neutrals


def write_mesh(asset, folder):
    folder.mkdir()
    if isinstance(asset, unreal.SkeletalMesh):
        # Keep point-to-weight identity together in the same editor export.
        materials = [s.material_interface for s in asset.get_editor_property("materials")]
        try:
            export_fbx(asset, folder / "skinned.fbx")
        except Exception:
            unreal.log_warning(traceback.format_exc())
        else:
            return dict(neutral_slots=write_materials(materials, folder))
    try:
        return write_geometry(asset, folder)
    except Exception:
        if not isinstance(asset, unreal.StaticMesh):
            raise
        # Geometry Script is optional in earlier engine versions.
        export_fbx(asset, folder / "garment.fbx")
        return dict()


def write_geometry(asset, folder):
    opts = unreal.GeometryScriptCopyMeshFromAssetOptions()
    opts.apply_build_settings = False
    opts.request_tangents = False
    lod = unreal.GeometryScriptMeshReadLOD()
    lod.lod_index = 0
    lod.lod_type = unreal.GeometryScriptLODType.SOURCE_MODEL
    lib = unreal.GeometryScript_AssetUtils
    if isinstance(asset, unreal.StaticMesh):
        mesh, outcome = lib.copy_mesh_from_static_mesh(asset, unreal.DynamicMesh(), opts, lod)
        materials = [s.material_interface for s in asset.get_editor_property("static_materials")]
    elif isinstance(asset, unreal.SkeletalMesh):
        mesh, outcome = lib.copy_mesh_from_skeletal_mesh(asset, unreal.DynamicMesh(), opts, lod)
        materials = [s.material_interface for s in asset.get_editor_property("materials")]
    else:
        raise ValueError("Expected an editable static or skeletal mesh")
    if outcome != unreal.GeometryScriptOutcomePins.SUCCESS:
        raise ValueError("Unreal could not read source LOD0")
    count = mesh.get_triangle_count()
    if not 0 < count <= 1500000:
        raise ValueError("Unsupported LOD0 face count")
    neutrals = write_materials(materials, folder)
    previous = None
    with (folder / "garment.obj").open("x", encoding="utf-8") as obj:
        obj.write("mtllib garment.mtl\ns 1\n")
        for i in range(mesh.get_vertex_count()):
            p, ok = mesh.get_vertex_position(i)
            if not ok:
                raise ValueError("Unsupported sparse vertex IDs")
            obj.write("v %.12g %.12g %.12g\n" % (p.x*.01, p.z*.01, p.y*.01))
        for i in range(count):
            indices, ok = mesh.get_triangle_indices(i)
            if not ok:
                raise ValueError("Unsupported sparse triangle IDs")
            a, b, c, ok = mesh.get_triangle_u_vs(0, i)
            if not ok:
                raise ValueError("Expected UV0 on all source triangles")
            slot, valid = mesh.get_triangle_material_id(i)
            if not valid or not 0 <= slot < max(1, len(materials)):
                raise ValueError("Invalid source material slot")
            if previous != slot:
                obj.write("usemtl Fabric%d\n" % slot)
                previous = slot
            for uv in (a, b, c):
                obj.write("vt %.10g %.10g\n" % (uv.x, 1.0-uv.y))
            obj.write("f %d/%d %d/%d %d/%d\n" % (indices.x+1, 3*i+1, indices.y+1, 3*i+2, indices.z+1, 3*i+3))
    return dict(triangles=count, neutral_slots=neutrals)


def extract():
    requested = json.loads((project / "selection.json").read_bytes())
    types = {row["path"]: row["kind"] for row in rows}
    response = []
    cache = {}
    for i, path in enumerate(requested):
        try:
            if types.get(path) not in ("MetaHumanWardrobeItem","ChaosClothAsset","ChaosOutfitAsset","StaticMesh","SkeletalMesh"):
                raise ValueError("The selection changed. Refresh the project.")
            source = mesh_source(path, types)
            if source not in cache:
                cache[source] = dict(index=i, source=source, **write_mesh(unreal.load_asset(source), project / str(i)))
            response.append(dict(path=path, **cache[source]))
        except Exception as error:
            response.append(dict(path=path, error=str(error)))
            unreal.log_warning(traceback.format_exc())
    with (project / "garments.json").open("x", encoding="utf-8") as out:
        json.dump(response, out)


if (project / "selection.json").is_file():
    extract()
