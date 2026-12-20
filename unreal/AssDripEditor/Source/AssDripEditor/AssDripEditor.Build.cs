using UnrealBuildTool;

public class AssDripEditor : ModuleRules
{
    public AssDripEditor(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PublicDependencyModuleNames.AddRange(new[] { "Core", "CoreUObject", "Engine" });
        PrivateDependencyModuleNames.AddRange(new[] {
            "MetaHumanCharacter", "MetaHumanCharacterEditor", "MetaHumanCoreTechLib",
            "AnimationCore", "AssetRegistry", "Json", "RHI", "MeshDescription", "StaticMeshDescription", "SkeletalMeshDescription", "UnrealEd"
        });
    }
}
