#include "AssDripCapture.h"
#include "ChaosClothAsset/ClothAsset.h"
#include "ChaosClothAsset/CollectionClothFacade.h"
#include "ChaosClothAsset/DeleteElementNode.h"
#include "ChaosClothAsset/SimulationDefaultConfigNode.h"
#include "ChaosCloth/ChaosClothConfig.h"
#include "PhysicsEngine/SkeletalBodySetup.h"
#include "Dataflow/DataflowGraph.h"
#include "Dataflow/DataflowObject.h"
#include "Dataflow/DataflowObjectInterface.h"
#include "Dataflow/DataflowVertexAttributeEditableNode.h"
#include "Engine/StaticMesh.h"
#include "AssetCompilingManager.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "Engine/SkeletalMesh.h"
#include "Rendering/SkeletalMeshRenderData.h"
#include "PhysicsAssetUtils.h"
#include "PhysicsEngine/PhysicsAsset.h"
#include "MeshDescription.h"
#include "Misc/PackageName.h"

namespace
{
    using namespace UE::Dataflow;
    using UE::Chaos::ClothAsset::FCollectionClothConstFacade;

    // Dataflow can weld vertices and split render corners. Use the actual positions
    // of each evaluated collection instead of assuming either ordering matches ADM1.
    struct FPaint
    {
        TMap<FVector3f, uint8> Values;
        TMultiMap<FIntVector, FVector3f> Cells;

        static FIntVector Cell(const FVector3f& P)
        {
            return FIntVector(FMath::FloorToInt(P.X * 1000.f),
                FMath::FloorToInt(P.Y * 1000.f), FMath::FloorToInt(P.Z * 1000.f));
        }

        void Add(const FVector3f& P, uint8 W)
        {
            if (uint8* Old = Values.Find(P)) *Old = FMath::Min(*Old, W);
            else
            {
                Cells.Add(Cell(P), P);
                Values.Add(P, W);
            }
        }

        int32 Find(const FVector3f& P) const
        {
            if (const uint8* W = Values.Find(P)) return *W;
            // Chaos averages coincident seam corners. Tolerate rounding of
            // that average up to 0.01 mm, never a different nearby panel.
            const FIntVector Base = Cell(P);
            float Best = 1.e-6f;
            int32 Result = INDEX_NONE;
            for (int32 X = -1; X <= 1; ++X)
            for (int32 Y = -1; Y <= 1; ++Y)
            for (int32 Z = -1; Z <= 1; ++Z)
            {
                const FIntVector Key = Base + FIntVector(X, Y, Z);
                for (auto It = Cells.CreateConstKeyIterator(Key); It; ++It)
                {
                    const float D = FVector3f::DistSquared(P, It.Value());
                    if (D < Best)
                    {
                        Best = D;
                        Result = Values.FindChecked(It.Value());
                    }
                }
            }
            return Result;
        }
    };

    bool PaintNode(FDataflowNode* Node, UObject* Owner, const FPaint& Paint, bool bRender)
    {
        if (!Node || Node->GetType() != TEXT("FChaosClothAssetWeightMapNode")) return false;
        auto* Editable = static_cast<FDataflowVertexAttributeEditableNode*>(Node);
        FDataflowInput* Input = Node->FindInput(FName(TEXT("Collection")));
        if (!Input) return false;
        FEngineContext Context(Owner);
        const auto Collection = MakeShared<FManagedArrayCollection>(Input->GetValue(Context, FManagedArrayCollection()));
        FCollectionClothConstFacade Cloth(Collection);
        if (!Cloth.IsValid()) return false;
        const auto Positions = bRender ? Cloth.GetRenderPosition() : Cloth.GetSimPosition3D();
        TArray<float> Weights;
        Weights.Reserve(Positions.Num());
        int32 Free = 0;
        for (const FVector3f& P : Positions)
        {
            const int32 Value = Paint.Find(P);
            if (Value == INDEX_NONE)
            {
                UE_LOG(LogTemp, Warning, TEXT("Unmatched cloth position %s"), *P.ToString());
                return false;
            }
            if (Value) ++Free;
            // Blend from skinning to the simulated surface over the first part of the ramp.
            Weights.Add(bRender ? 1.f - FMath::Min(Value / 32.f, 1.f) : Value / 255.f);
        }
        if (!Free || Free == Weights.Num()) return false;
        Editable->SetVertexAttributeValues(Context, Weights, {});
        Node->Invalidate();
        TArray<float> Stored;
        Editable->GetVertexAttributeValues(Context, Stored);
        return Stored == Weights;
    }

    constexpr float ContactClearance = 0.45f;

    // The automatic pelvis capsule can end below the waist. Cover the gap
    // for hanging details that end near the hips. Work in the Full Body
    // reference pose (cm, Z up) and never expand through loose cloth at rest.
    void SupportWaist(USkeletalBodySetup& Setup, const FTransform& Pelvis,
        const FVector& Thigh, const TArray<FVector>& Moving)
    {
        const FVector Origin = Pelvis.GetLocation();
        const double Span = FMath::Abs(Thigh.X - Origin.X);
        if (Span < 1.0) return;
        bool bNearWaist = false;
        for (const FVector& Point : Moving)
        {
            const FVector Offset = Point - Origin;
            if (Offset.Z < -Span) return;
            if (Offset.Z < 2.0 * Span && Offset.SizeSquared2D() < FMath::Square(2.5 * Span))
                bNearWaist = true;
        }
        if (!bNearWaist) return;
        const FVector Half(0.8 * Span, 0, 0);
        for (const double Height : {0.0, 0.7 * Span})
        {
            const FVector Center = Origin + FVector(0, 0, Height);
            const FVector A = Center - Half, B = Center + Half;
            double DistanceSq = FMath::Square(1.22 * Span + ContactClearance);
            for (const FVector& Point : Moving)
                DistanceSq = FMath::Min(DistanceSq, FMath::PointDistToSegmentSquared(Point, A, B));
            const double Radius = FMath::Sqrt(DistanceSq) - ContactClearance;
            if (Radius < 0.1) continue;
            const FVector LocalA = Pelvis.InverseTransformPosition(A);
            const FVector LocalB = Pelvis.InverseTransformPosition(B);
            FKSphylElem& Shape = Setup.AggGeom.SphylElems.AddDefaulted_GetRef();
            Shape.Center = (LocalA + LocalB) * 0.5;
            Shape.Rotation = FRotationMatrix::MakeFromZ(LocalB - LocalA).Rotator();
            Shape.Length = float((LocalB - LocalA).Size());
            Shape.Radius = float(Radius);
        }
    }
}

FString UAssDripCapture::CreateFabricCollider(USkinnedAsset* Asset, USkeletalMesh* Body,
        UStaticMesh* Garment, const TArray<uint8>& Movement)
{
    if (!IsInGameThread() || !Cast<UChaosClothAsset>(Asset) || !Body ||
        !Asset->GetPathName().StartsWith(TEXT("/Game/AssDrip/Builds/")) ||
        FPackageName::DoesPackageExist(Asset->GetPackage()->GetName()))
        return TEXT("Expected an unsaved cloth asset and a Full Body");
    const FMeshDescription* Mesh = Garment ? Garment->GetMeshDescription(0) : nullptr;
    if (!Mesh || Mesh->Vertices().Num() != Movement.Num() ||
        FPackageName::GetLongPackagePath(Garment->GetPackage()->GetName()) !=
        FPackageName::GetLongPackagePath(Asset->GetPackage()->GetName()))
        return TEXT("Missing garment for fabric collision");
    const FString Name = TEXT("PH_") + Asset->GetName();
    const FString Path = FPackageName::GetLongPackagePath(Asset->GetPackage()->GetName()) / Name;
    if (FindPackage(nullptr, *Path) || FPackageName::DoesPackageExist(Path))
        return TEXT("Fabric collider already exists");
    FAssetCompilingManager::Get().FinishCompilationForObjects({Body});
    if (!Body->GetResourceForRendering() || Body->GetResourceForRendering()->LODRenderData.IsEmpty())
        return TEXT("Full Body has no render data");
    UPhysicsAsset* Collider = NewObject<UPhysicsAsset>(CreatePackage(*Path), *Name, RF_Public | RF_Standalone | RF_Transactional);
    FPhysAssetCreateParams Params;
    Params.MinBoneSize = 12.f;
    Params.bCreateConstraints = false;
    FText Reason;
    if (!FPhysicsAssetUtils::CreateFromSkeletalMesh(Collider, Body, Params, Reason, false, false) ||
        Collider->SkeletalBodySetups.IsEmpty()) return TEXT("Could not build fabric collision. ") + Reason.ToString();
    // Physics Asset generation encloses the skin, which can launch loose
    // details outwards even at rest. Limit each capsule against the actual
    // loose points in its bone space, leaving room for contact thickness.
    const FReferenceSkeleton& Rig = Body->GetRefSkeleton();
    TArray<FTransform> Pose = Rig.GetRefBonePose();
    for (int32 I = 1; I < Pose.Num(); ++I)
    {
        const int32 Parent = Rig.GetParentIndex(I);
        if (Parent >= 0 && Parent < I) Pose[I] *= Pose[Parent];
    }
    const auto Positions = Mesh->GetVertexPositions();
    TArray<FVector> Moving;
    for (FVertexID Id : Mesh->Vertices().GetElementIDs())
    {
        if (!Movement.IsValidIndex(Id.GetValue())) return TEXT("Noncompact source vertices");
        if (Movement[Id.GetValue()]) Moving.Add(FVector(Positions[Id]));
    }
    const int32 Knee = Rig.FindBoneIndex(TEXT("calf_l"));
    const int32 Thigh = Rig.FindBoneIndex(TEXT("thigh_r"));
    const bool bLongDrape = Pose.IsValidIndex(Knee) && Moving.ContainsByPredicate([&](const FVector& Point)
    {
        return Point.Z < Pose[Knee].GetLocation().Z;
    });
    for (USkeletalBodySetup* Setup : Collider->SkeletalBodySetups)
    {
        const int32 Bone = Rig.FindBoneIndex(Setup->BoneName);
        if (!Pose.IsValidIndex(Bone)) return TEXT("Invalid collision bone");
        // Twist bones own only part of each leg's skin. The default capsules
        // leave gaps between their ends when the knee bends. Pad the adjacent
        // segments for a long hem, keeping the kneecap itself unchanged so
        // that it cannot catch and stretch a folded panel.
        float Support = 1.f;
        if (bLongDrape)
        {
            const FString NameOfBone = Setup->BoneName.ToString();
            if (NameOfBone.StartsWith(TEXT("calf_twist_"))) Support = 1.26f;
            else if (NameOfBone.StartsWith(TEXT("thigh_twistCor_02_"))) Support = 1.12f;
        }
        for (FKSphylElem& Shape : Setup->AggGeom.SphylElems)
        {
            const FVector Half = Shape.Rotation.RotateVector(FVector::UpVector) * (0.5 * Shape.Length);
            const FVector A = Shape.Center - Half, B = Shape.Center + Half;
            // The nearest loose point in the actual garment limits expansion,
            // including the original contact allowance.
            const float Radius = Shape.Radius + FMath::Max(0.f, Shape.Radius - ContactClearance) * (Support - 1.f);
            double DistanceSq = FMath::Square(double(Radius));
            for (const FVector& Point : Moving)
            {
                const FVector Local = Pose[Bone].InverseTransformPosition(Point);
                DistanceSq = FMath::Min(DistanceSq, FMath::PointDistToSegmentSquared(Local, A, B));
            }
            Shape.Radius = FMath::Max(0.1f, float(FMath::Sqrt(DistanceSq)) - ContactClearance);
        }
        if (!bLongDrape && Setup->BoneName == TEXT("pelvis") && Pose.IsValidIndex(Thigh))
            SupportWaist(*Setup, Pose[Bone], Pose[Thigh].GetLocation(), Moving);
        Setup->InvalidatePhysicsData();
    }
    FAssetRegistryModule::AssetCreated(Collider);
    Collider->MarkPackageDirty();
    return Collider->GetPathName();
}

FString UAssDripCapture::BindFabric(USkinnedAsset* Asset, UStaticMesh* Garment, const TArray<uint8>& Movement)
{
    UChaosClothAsset* Cloth = Cast<UChaosClothAsset>(Asset);
    if (!IsInGameThread() || !Cloth || !Garment || Movement.Num() < 3 || Movement.Num() > 1000000)
        return TEXT("Missing fabric input");
    const FString Root = FPackageName::GetLongPackagePath(Garment->GetPackage()->GetName());
    UDataflow* Flow = Cloth->GetDataflow();
    if (!Root.StartsWith(TEXT("/Game/AssDrip/Builds/")) ||
        FPackageName::GetLongPackagePath(Cloth->GetPackage()->GetName()) != Root ||
        FPackageName::DoesPackageExist(Cloth->GetPackage()->GetName()) ||
        !Flow || !Flow->IsIn(Cloth) || !Flow->GetDataflow())
        return TEXT("Expected a new embedded cloth graph in the same build");

    const FMeshDescription* Mesh = Garment->GetMeshDescription(0);
    if (!Mesh || Mesh->Vertices().Num() != Movement.Num()) return TEXT("Wrong fabric map size");
    FPaint Paint;
    const auto Positions = Mesh->GetVertexPositions();
    for (FVertexID Id : Mesh->Vertices().GetElementIDs())
    {
        if (!Movement.IsValidIndex(Id.GetValue())) return TEXT("Noncompact source vertices");
        Paint.Add(Positions[Id], Movement[Id.GetValue()]);
    }

    // MetaHuman resizes the entire display mesh through the simulation
    // surface, including pinned regions. Without local support a vertex
    // on a cuff can end up metres away from the character.
    // Exclude only degenerate triangles from the simulation surface.
    const auto Graph = Flow->GetDataflow();
    const auto Defaults = Graph->FindBaseNode(TEXT("FabricConfig"));
    if (!Defaults || Defaults->GetType() != TEXT("FChaosClothAssetSimulationDefaultConfigNode"))
        return TEXT("Missing fabric configuration");
    auto* Config = static_cast<FChaosClothAssetSimulationDefaultConfigNode*>(Defaults.Get());
    if (!Config->SimulationConfig || !Config->SharedSimulationConfig) return TEXT("Missing solver settings");
    Config->SharedSimulationConfig->IterationCount = 6;
    Config->SharedSimulationConfig->SubdivisionCount = 2;
    Config->SimulationConfig->CollisionThickness = 0.3f;
    Config->SimulationConfig->FrictionCoefficient = 0.35f;
    Config->SimulationConfig->DampingCoefficient = 0.055f;
    Config->SimulationConfig->LocalDampingCoefficient = 0.05f;
    Config->Invalidate();

    const auto Cut = Graph->FindBaseNode(TEXT("SimulationRegion"));
    if (!Cut || Cut->GetType() != TEXT("FChaosClothAssetDeleteElementNode"))
        return TEXT("Missing simulation region");
    auto* Trim = static_cast<FChaosClothAssetDeleteElementNode*>(Cut.Get());
    FDataflowInput* Input = Cut->FindInput(FName(TEXT("Collection")));
    if (!Input) return TEXT("Missing imported geometry");
    FEngineContext Context(Cloth);
    const auto Collection = MakeShared<FManagedArrayCollection>(Input->GetValue(Context, FManagedArrayCollection()));
    FCollectionClothConstFacade Source(Collection);
    if (!Source.IsValid()) return TEXT("Invalid source geometry");
    const auto V = Source.GetSimPosition3D();
    const auto Faces = Source.GetSimIndices3D();
    // The UE 5.9 ProxyDeformer stores its simulation indices as uint16.
    // Stop before it produces an empty mapping with a handled ensure.
    if (V.Num() > int32(TNumericLimits<uint16>::Max()) + 1)
        return TEXT("Chaos Cloth supports 65,536 simulation points. Simplify the garment or export the pieces separately.");
    TArray<int32> Remove;
    for (int32 I = 0; I < Faces.Num(); ++I)
    {
        const FIntVector3 F = Faces[I];
        if (!V.IsValidIndex(F.X) || !V.IsValidIndex(F.Y) || !V.IsValidIndex(F.Z))
            return TEXT("Invalid simulation triangle");
        const FVector3f A = V[F.X], B = V[F.Y], C = V[F.Z];
        if (FVector3f::CrossProduct(B - A, C - A).SizeSquared() < UE_SMALL_NUMBER)
            Remove.Add(I);
    }
    if (Remove.Num() == Faces.Num()) return TEXT("No usable moving triangles");
    // On the native DeleteElement node an empty list means delete the whole group.
    Trim->Group.Name = Remove.IsEmpty() ? FString() : TEXT("SimFaces");
    Trim->Elements = MoveTemp(Remove);
    Trim->Invalidate();
    if (!PaintNode(Graph->FindBaseNode(TEXT("Travel")).Get(), Cloth, Paint, false))
        return TEXT("Could not map garment weights to the simulation mesh. Include a pinned edge.");
    if (!PaintNode(Graph->FindBaseNode(TEXT("Attachment")).Get(), Cloth, Paint, true))
        return TEXT("Could not map garment weights to the render mesh");
    return FString();
}

// Obtain indices after the native importer has welded corners and removed
// degenerate faces. A dangling panel can have no fixed points of its own
// even though it overlaps a second panel that is attached to the rig.
FString UAssDripCapture::FabricSeams(USkinnedAsset* Asset)
{
    UChaosClothAsset* Cloth = Cast<UChaosClothAsset>(Asset);
    if (!IsInGameThread() || !Cloth || !Cloth->GetDataflow() ||
        !Cloth->GetPathName().StartsWith(TEXT("/Game/AssDrip/Builds/")) ||
        FPackageName::DoesPackageExist(Cloth->GetPackage()->GetName())) return TEXT("Expected a new cloth asset");
    const auto Graph = Cloth->GetDataflow()->GetDataflow();
    if (!Graph) return TEXT("Missing cloth dataflow");
    const auto Mapping = Graph->FindBaseNode(TEXT("Mapping"));
    FDataflowInput* Input = Mapping ? Mapping->FindInput(FName(TEXT("Collection"))) : nullptr;
    if (!Input) return TEXT("Missing garment mapping");
    FEngineContext Context(Cloth);
    const auto Collection = MakeShared<FManagedArrayCollection>(Input->GetValue(Context, FManagedArrayCollection()));
    FCollectionClothConstFacade Surface(Collection);
    if (!Surface.IsValid()) return TEXT("Invalid cloth collection");
    const auto Points = Surface.GetSimPosition3D();
    const auto Travel = Surface.GetWeightMap(TEXT("MaxDistance"));
    const int32 Count = Points.Num();
    if (!Count || Count > 65536 || Travel.Num() != Count) return TEXT("Missing simulation weights");

    TArray<int32> Parent;
    Parent.Reserve(Count);
    for (int32 I = 0; I < Count; ++I) Parent.Add(I);
    auto Root = [&Parent](int32 I)
    {
        while (Parent[I] != I)
        {
            Parent[I] = Parent[Parent[I]];
            I = Parent[I];
        }
        return I;
    };
    for (const FIntVector3& Face : Surface.GetSimIndices3D())
    {
        if (!Points.IsValidIndex(Face.X) || !Points.IsValidIndex(Face.Y) || !Points.IsValidIndex(Face.Z))
            return TEXT("Invalid simulation face");
        const int32 A = Root(Face.X);
        Parent[Root(Face.Y)] = A;
        Parent[Root(Face.Z)] = A;
    }
    TArray<float> Low, High;
    Low.Init(1.f, Count);
    High.Init(0.f, Count);
    for (int32 I = 0; I < Count; ++I)
    {
        const int32 Part = Root(I);
        Parent[I] = Part;
        Low[Part] = FMath::Min(Low[Part], Travel[I]);
        High[Part] = FMath::Max(High[Part], Travel[I]);
    }

    // Work in cm. Look for an overlap only at the supported end of a
    // gradient. Skip isolated hardware, straps that already have a pin,
    // unrelated solid surfaces and fully released uniform selections.
    constexpr float Reach = 2.8f;
    auto Cell = [](const FVector3f& P)
    {
        return FIntVector(FMath::FloorToInt(P.X / Reach), FMath::FloorToInt(P.Y / Reach),
                          FMath::FloorToInt(P.Z / Reach));
    };
    TMultiMap<FIntVector, int32> Cells;
    for (int32 I = 0; I < Count; ++I)
        if (Low[Parent[I]] == 0.f && Travel[I] > 0.f && Travel[I] < 0.63f)
            Cells.Add(Cell(Points[I]), I);

    FString Result(TEXT("["));
    int32 NumLinks = 0;
    int32 Comparisons = 0;
    for (int32 I = 0; I < Count; ++I)
    {
        const int32 Part = Parent[I];
        if (Low[Part] <= 0.f || High[Part] < 0.5f || Travel[I] > 0.48f) continue;
        const FIntVector Base = Cell(Points[I]);
        float Best = Reach * Reach;
        int32 Match = INDEX_NONE;
        for (int32 X = -1; X <= 1; ++X)
        for (int32 Y = -1; Y <= 1; ++Y)
        for (int32 Z = -1; Z <= 1; ++Z)
        {
            const FIntVector Key = Base + FIntVector(X, Y, Z);
            for (auto It = Cells.CreateConstKeyIterator(Key); It; ++It)
            {
                if (++Comparisons > 16000000) return TEXT("Too many coincident panels. Simplify the garment.");
                const int32 J = It.Value();
                const float Sq = FVector3f::DistSquared(Points[I], Points[J]);
                if (Sq < Best && FMath::Abs(Travel[I] - Travel[J]) < 0.15f)
                {
                    Best = Sq;
                    Match = J;
                }
            }
        }
        if (Match == INDEX_NONE) continue;
        if (NumLinks++) Result += TEXT(",");
        Result += FString::Printf(TEXT("[%d,%d,%.8f]"), I, Match, FMath::Sqrt(Best));
    }
    Result += TEXT("]");
    if (NumLinks)
    {
        const auto Defaults = Graph->FindBaseNode(TEXT("FabricConfig"));
        if (!Defaults || Defaults->GetType() != TEXT("FChaosClothAssetSimulationDefaultConfigNode"))
            return TEXT("Missing cloth defaults");
        auto* Config = static_cast<FChaosClothAssetSimulationDefaultConfigNode*>(Defaults.Get());
        if (!Config->SimulationConfig) return TEXT("Missing collision properties");
        Config->SimulationConfig->FrictionCoefficient = 0.2f;
        Config->Invalidate();
    }
    return Result;
}

FString UAssDripCapture::InspectFabric(USkinnedAsset* Asset)
{
    const UChaosClothAssetBase* Cloth = Cast<UChaosClothAssetBase>(Asset);
    if (!IsInGameThread() || !Cloth || !Cloth->HasValidClothSimulationModels() ||
        !Cloth->GetNumClothSimulationModels() || !Cloth->GetClothSimulationModel(0) ||
        Cloth->GetCollections(0).IsEmpty())
        return TEXT("Missing cloth model");
    FCollectionClothConstFacade Data(Cloth->GetCollections(0)[0]);
    if (!Data.IsValid()) return TEXT("Missing cloth data");
    const auto Travel = Data.GetWeightMap(TEXT("MaxDistance"));
    const auto Blend = Data.GetRenderDeformerSkinningBlend();
    if (Travel.Num() != Data.GetNumSimVertices3D() || Blend.Num() != Data.GetNumRenderVertices())
        return TEXT("Incomplete cloth maps");
    int32 Pinned = 0, Moving = 0;
    for (float W : Travel) if (W == 0.f) ++Pinned;
    for (float W : Blend) if (W < 1.f) ++Moving;
    const UPhysicsAsset* Collider = Cloth->GetPhysicsAssetForModel(0);
    return FString::Printf(TEXT("sim=%d pinned=%d moving=%d render=%d bodies=%d"),
        Travel.Num(), Pinned, Moving, Blend.Num(), Collider ? Collider->SkeletalBodySetups.Num() : 0);
}
