#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "AssDripCapture.generated.h"

class USkeletalMesh;
class USkeleton;
class UMaterialInterface;
class USkinnedAsset;
class UMetaHumanCharacter;

UCLASS()
class ASSDRIPEDITOR_API UAssDripCapture : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()

public:
    /** Read a transient editor preview without creating a skeletal mesh or saving the character. */
    UFUNCTION(BlueprintCallable, Category = "AssDrip")
    static FString PreviewBody(UMetaHumanCharacter* Character);

    /** Read the active editor shader model, including launch overrides. */
    UFUNCTION(BlueprintPure, Category = "AssDrip")
    static bool IsShaderModel6Active();

    /** Write LOD0 and reference bone data to a new capture in Saved/AssDrip. Returns an error or the empty string. */
    UFUNCTION(BlueprintCallable, Category = "AssDrip")
    static FString CaptureBody(USkeletalMesh* Mesh, const FString& CaptureId);

    /** Only for a fresh working copy and its own duplicate skeleton. Never changes the bone table. */
    UFUNCTION(BlueprintCallable, Category = "AssDrip")
    static bool AssignWorkingSkeleton(USkeletalMesh* Mesh, USkeleton* Skeleton);

    /** Convert a checked static ADM1 to a new mesh in the reserved build folder. */
    UFUNCTION(BlueprintCallable, Category = "AssDrip")
    static FString CreateStaticGarment(const TArray<uint8>& Data, const FString& Slug,
        const FString& BuildId, const TArray<FString>& Slots, const TArray<UMaterialInterface*>& Materials,
        int32 SourceIndex = 0);

    /** Count the actual built render resources of a cloth or outfit asset. */
    UFUNCTION(BlueprintCallable, Category = "AssDrip")
    static FString InspectRenderData(USkinnedAsset* Asset);
};
