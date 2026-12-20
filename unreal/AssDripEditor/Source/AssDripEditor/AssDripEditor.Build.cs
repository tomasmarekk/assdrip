using UnrealBuildTool;

public class AssDripEditor : ModuleRules
{
    public AssDripEditor(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PublicDependencyModuleNames.AddRange(new[] { "Core", "CoreUObject", "Engine" });
        PrivateDependencyModuleNames.AddRange(new[] {
            "AnimationCore", "Json", "MeshDescription", "StaticMeshDescription", "SkeletalMeshDescription", "UnrealEd"
        });
    }
}
