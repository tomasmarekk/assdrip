#include "AssDripCapture.h"
#include "AssetCompilingManager.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "Engine/SkinnedAsset.h"
#include "Engine/StaticMesh.h"
#include "Materials/MaterialInterface.h"
#include "MeshDescription.h"
#include "Misc/PackageName.h"
#include "Rendering/SkeletalMeshRenderData.h"
#include "Serialization/MemoryReader.h"
#include "StaticMeshAttributes.h"
#include "UObject/Package.h"

namespace
{
    bool IsSlug(const FString& Value)
    {
        if (Value.IsEmpty() || Value.Len() > 40 || !FChar::IsAlpha(Value[0])) return false;
        for (TCHAR C : Value)
            if (C > 127 || (!FChar::IsAlnum(C) && C != TEXT('_'))) return false;
        return true;
    }

    bool IsBuild(const FString& Value)
    {
        if (Value.Len() != 18 || !Value.StartsWith(TEXT("B_"), ESearchCase::CaseSensitive)) return false;
        for (int32 I = 2; I < 18; ++I)
            if (!FChar::IsHexDigit(Value[I]) || FChar::IsUpper(Value[I])) return false;
        return true;
    }

    struct FSourceFace
    {
        uint32 Index[3];
        uint32 Slot;
    };
}

FString UAssDripCapture::CreateStaticGarment(const TArray<uint8>& Data, const FString& Slug,
    const FString& BuildId, const TArray<FString>& Slots, const TArray<UMaterialInterface*>& Materials, int32 SourceIndex,
    bool bSimulationSurface)
{
    if (!IsInGameThread() || !IsSlug(Slug) || !IsBuild(BuildId) || Data.Num() < 32 ||
        SourceIndex < 0 || SourceIndex >= 8)
        return TEXT("Invalid build parameters");
    const FString Folder = TEXT("/Game/AssDrip/Builds/") + Slug / BuildId;
    const FString Name = (bSimulationSurface ? TEXT("SM_Drape_") : TEXT("SM_")) + Slug +
        (SourceIndex == 0 ? FString() : FString::Printf(TEXT("_%02d"), SourceIndex + 1));
    const FString Path = Folder / Name;
    if (FindPackage(nullptr, *Path) || FPackageName::DoesPackageExist(Path))
        return TEXT("Static mesh already exists");

    FMemoryReader Ar(Data, true);
    uint32 Magic, V, F, U, S, B, K, Reserved;
    Ar << Magic << V << F << U << S << B << K << Reserved;
    if (Magic != 0x314d4441 || V < 3 || V > 1000000 || F < 1 || F > 250000 ||
        U < 1 || U > 4 || S < 1 || S > 32 || B || K || Reserved ||
        Slots.Num() != int32(S) || Materials.Num() != int32(S) ||
        32LL + 24LL*V + 16LL*F + 12LL*F*(7 + 2*U) + 4LL*(V+1) != Data.Num())
        return TEXT("Expected static ADM1 with matching slots");
    FMeshDescription MD;
    FStaticMeshAttributes Attributes(MD);
    Attributes.Register();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(U);
    auto Positions = MD.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto Names = Attributes.GetPolygonGroupMaterialSlotNames();
    TSet<FName> UniqueNames;
    for (int32 I = 0; I < Slots.Num(); ++I)
    {
        const FName Slot(*Slots[I]);
        if (!IsSlug(Slots[I]) || UniqueNames.Contains(Slot) || !Materials[I] ||
            !Materials[I]->GetPathName().StartsWith(Folder + TEXT("/"))) return TEXT("Invalid working material");
        UniqueNames.Add(Slot);
        Names[MD.CreatePolygonGroup()] = Slot;
    }
    // The render source keeps every ADM1 point. A separate simulation source
    // can share exact positions across corner splits without losing UVs.
    TArray<FVertexID> Points;
    Points.Reserve(V);
    TMap<FVector3f, FVertexID> Joined;
    MD.ReserveNewVertices(V);
    MD.ReserveNewVertexInstances(F * 3);
    MD.ReserveNewTriangles(F);
    for (uint32 I = 0; I < V; ++I)
    {
        double X, Y, Z;
        Ar << X << Y << Z;
        // Only profiles captured with the matching X,Z,Y basis are admitted by the bridge.
        const FVector3f P(X * 100., Z * 100., Y * 100.);
        if (P.ContainsNaN() || P.GetAbsMax() > 100000.f) return TEXT("Invalid garment position");
        if (bSimulationSurface)
        {
            if (const FVertexID* Existing = Joined.Find(P))
            {
                Points.Add(*Existing);
                continue;
            }
        }
        const FVertexID Point = MD.CreateVertex();
        Positions[Point] = P;
        Points.Add(Point);
        if (bSimulationSurface) Joined.Add(P, Point);
    }
    TArray<FSourceFace> Faces;
    Faces.SetNumUninitialized(F);
    for (FSourceFace& Face : Faces)
    {
        for (uint32& Id : Face.Index)
        {
            Ar << Id;
            if (Id >= V) return TEXT("Invalid garment index");
        }
        Ar << Face.Slot;
        const auto Point = [&](int32 I) { return Positions[Points[Face.Index[I]]]; };
        if (Face.Slot >= S || FVector3f::CrossProduct(Point(1)-Point(0), Point(2)-Point(0)).IsNearlyZero(1.e-10f))
            return TEXT("Invalid slot or degenerate face");
    }
    for (const FSourceFace& Face : Faces)
    {
        TArray<FVertexInstanceID, TInlineAllocator<3>> Corners;
        for (uint32 Id : Face.Index)
        {
            const FVertexInstanceID Corner = MD.CreateVertexInstance(Points[Id]);
            Corners.Add(Corner);
            FVector3f N, T;
            float Sign;
            Ar << N.X << N.Z << N.Y << T.X << T.Z << T.Y << Sign;
            if (N.ContainsNaN() || T.ContainsNaN() || FMath::Abs(Sign) != 1.f ||
                FMath::Abs(N.Size()-1.f)>1.e-4f || FMath::Abs(T.Size()-1.f)>1.e-4f ||
                FMath::Abs(FVector3f::DotProduct(N,T))>1.e-4f) return TEXT("Invalid tangent frame");
            Normals[Corner] = N;
            Tangents[Corner] = T;
            Signs[Corner] = -Sign;
            for (uint32 J = 0; J < U; ++J)
            {
                FVector2f UV;
                Ar << UV.X << UV.Y;
                if (UV.ContainsNaN()) return TEXT("Invalid UV");
                UVs.Set(Corner, J, UV);
            }
        }
        MD.CreateTriangle(FPolygonGroupID(Face.Slot), Corners);
    }
    for (uint32 I = 0; I <= V; ++I)
    {
        uint32 Offset;
        Ar << Offset;
        if (Offset) return TEXT("Nonzero static skin offset");
    }
    if (Ar.IsError() || !Ar.AtEnd()) return TEXT("Invalid payload");

    UPackage* Package = CreatePackage(*Path);
    UStaticMesh* Mesh = NewObject<UStaticMesh>(Package, *Name, RF_Public | RF_Standalone | RF_Transactional);
    Mesh->InitResources();
    Mesh->SetLightingGuid();
    FStaticMeshSourceModel& Source = Mesh->AddSourceModel();
    Source.BuildSettings.bRecomputeNormals = false;
    Source.BuildSettings.bRecomputeTangents = false;
    Source.BuildSettings.bGenerateLightmapUVs = false;
    Source.BuildSettings.bUseFullPrecisionUVs = true;
    Source.BuildSettings.bUseHighPrecisionTangentBasis = true;
    for (int32 I = 0; I < Slots.Num(); ++I)
        Mesh->GetStaticMaterials().Emplace(Materials[I], FName(*Slots[I]), FName(*Slots[I]));
    Mesh->CreateMeshDescription(0, MoveTemp(MD));
    Mesh->CommitMeshDescription(0);
    FAssetRegistryModule::AssetCreated(Mesh);
    Mesh->Build(false);
    Mesh->MarkPackageDirty();
    return Mesh->GetNumTriangles(0) == int32(F) ? FString() : TEXT("Triangle count changed during build");
}

FString UAssDripCapture::InspectRenderData(USkinnedAsset* Asset)
{
    if (!Asset || !Asset->GetPathName().StartsWith(TEXT("/Game/AssDrip/Builds/"))) return TEXT("Invalid asset");
    FAssetCompilingManager::Get().FinishCompilationForObjects({Asset});
    const FSkeletalMeshRenderData* Data = Asset->GetResourceForRendering();
    if (!Data || Data->LODRenderData.IsEmpty()) return TEXT("No render data");
    const auto& LOD = Data->LODRenderData[0];
    return FString::Printf(TEXT("lods=%d vertices=%u triangles=%d sections=%d bones=%d"),
        Data->LODRenderData.Num(), LOD.GetNumVertices(), LOD.GetTotalFaces(), LOD.RenderSections.Num(),
        Asset->GetRefSkeleton().GetRawBoneNum());
}
