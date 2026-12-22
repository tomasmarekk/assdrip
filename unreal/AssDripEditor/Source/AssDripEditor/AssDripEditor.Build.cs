using UnrealBuildTool;

public class AssDripEditor : ModuleRules
{
    public AssDripEditor(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PublicDependencyModuleNames.AddRange(new[] { "Core", "CoreUObject", "Engine" });
        PrivateDependencyModuleNames.AddRange(new[] {
            "MetaHumanCharacter", "MetaHumanCharacterEditor", "MetaHumanCoreTechLib",
            "ChaosClothAsset", "ChaosClothAssetEngine", "ChaosClothAssetDataflowNodes", "DataflowNodes",
            "DataflowEngine", "DataflowCore", "GeometryCollectionEngine", "Chaos", "RenderCore", "PhysicsUtilities", "PhysicsCore", "ChaosCloth",
            "HairStrandsCore", "AnimationCore", "AssetRegistry", "Json", "RHI", "MeshDescription", "StaticMeshDescription", "SkeletalMeshDescription", "UnrealEd"
        });
    }
}
