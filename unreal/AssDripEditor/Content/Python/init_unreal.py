import unreal

if "-run=" not in unreal.SystemLibrary.get_command_line().lower():
    import assdrip_menu
    assdrip_menu.defer_install()
