def dependencies(items):
    content = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_content_dir()))
    paths = [str(content / (key[len("/Game/"):] + ".uasset")) for key in items]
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
