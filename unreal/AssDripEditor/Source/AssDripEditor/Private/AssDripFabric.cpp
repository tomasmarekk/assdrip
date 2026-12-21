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
#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"
#endif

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

    // Chaos builds capsules from skin weights. On a Full Body the end
    // of a finger may have no body of its own. Leave at least the same
    // allowance to the user's moving cloth as for the generated shapes.
    bool AddSupport(USkeletalBodySetup& Setup, const FTransform& Bone, const TArray<FVector>& Moving,
        const FVector& A, const FVector& B, double Radius)
    {
        if ((A - B).IsNearlyZero() || Radius < 0.1) return false;
        double DistanceSq = FMath::Square(Radius + ContactClearance);
        for (const FVector& Point : Moving)
            DistanceSq = FMath::Min(DistanceSq, FMath::PointDistToSegmentSquared(Point, A, B));
        Radius = FMath::Sqrt(DistanceSq) - ContactClearance;
        if (Radius < 0.1) return false;
        const FVector LocalA = Bone.InverseTransformPosition(A);
        const FVector LocalB = Bone.InverseTransformPosition(B);
        FKSphylElem& Shape = Setup.AggGeom.SphylElems.AddDefaulted_GetRef();
        Shape.Center = (LocalA + LocalB) * 0.5;
        Shape.Rotation = FRotationMatrix::MakeFromZ(LocalB - LocalA).Rotator();
        Shape.Length = float((LocalB - LocalA).Size());
        Shape.Radius = float(Radius);
        return true;
    }

    // Only add contact shapes for a hem spanning the legs. Fitted trouser
    // legs, sleeve trim and hanging straps keep their original colliders.
    bool HasWideHem(const TArray<FVector>& Moving, double KneeHeight, double CenterX, double Span)
    {
        if (Span < 1.) return false;
        bool Left = false, Right = false;
        for (const FVector& Point : Moving)
        {
            if (Point.Z >= KneeHeight) continue;
            Left |= Point.X > CenterX + 0.55 * Span;
            Right |= Point.X < CenterX - 0.55 * Span;
            if (Left && Right) return true;
        }
        return false;
    }

    void SupportHem(USkeletalBodySetup& Setup, const FReferenceSkeleton& Rig, const TArray<FTransform>& Pose,
        int32 Index, const TArray<FVector>& Moving, double ThighLength)
    {
        const FTransform& Bone = Pose[Index];
        const FString Name = Setup.BoneName.ToString();
        if (Name == TEXT("pelvis"))
        {
            // The automatic capsule can follow the skirt down to the
            // shins. It then catches the cloth while both legs swing.
            const FVector P = Bone.GetLocation();
            const int32 Count = Setup.AggGeom.SphylElems.Num();
            if (Count == 1 && Setup.AggGeom.SphylElems[0].Length > ThighLength &&
                AddSupport(Setup, Bone, Moving, P - FVector::UpVector * (0.25 * ThighLength),
                    P - FVector::UpVector * (0.02 * ThighLength), 0.23 * ThighLength))
            {
                Setup.AggGeom.SphylElems.RemoveAt(0);
            }
            return;
        }
        const FString Side = Name.Right(2);
        if (Side != TEXT("_l") && Side != TEXT("_r")) return;
        const auto Joint = [&](const FString& Stem)
        {
            return Rig.FindBoneIndex(FName(*(Stem + Side)));
        };
        if (Name.StartsWith(TEXT("index_01_")) || Name.StartsWith(TEXT("middle_01_")) ||
            Name.StartsWith(TEXT("ring_01_")))
        {
            const FString Digit = Name.LeftChop(4);
            const int32 Second = Joint(Digit + TEXT("02"));
            const int32 Third = Joint(Digit + TEXT("03"));
            if (!Pose.IsValidIndex(Second) || !Pose.IsValidIndex(Third)) return;
            const FVector A = Bone.GetLocation();
            const FVector B = Pose[Second].GetLocation(), C = Pose[Third].GetLocation();
            const double Length = FVector::Dist(A, B);
            // Overlapping finger supports form a smooth palm for the
            // cloth to slide over instead of catching on individual tips.
            AddSupport(Setup, Bone, Moving, A, C + (C - B).GetSafeNormal() * (0.51 * Length), 0.57 * Length);
        }
        if (!Name.StartsWith(TEXT("thigh_twistCor_"))) return;
        const int32 Knee = Joint(TEXT("calf_correctiveRoot"));
        const int32 Hip = Joint(TEXT("thigh_correctiveRoot"));
        if (!Pose.IsValidIndex(Knee) || !Pose.IsValidIndex(Hip)) return;
        const FVector K = Pose[Knee].GetLocation(), H = Pose[Hip].GetLocation();
        const FVector Leg = K - H;
        if (Name.StartsWith(TEXT("thigh_twistCor_01_")))
        {
            AddSupport(Setup, Bone, Moving, H + Leg * 0.17, H + Leg * 0.34, 0.20 * Leg.Size());
        }
        else if (Name.StartsWith(TEXT("thigh_twistCor_02_")) && Setup.AggGeom.SphylElems.Num() == 1)
        {
            const FVector T = Bone.GetLocation();
            // Bridge the front of the knee (+Y on the Full Body), leaving
            // the hollow behind it open. A concentric support can trap a
            // panel on the first frame if a walk starts mid-stride.
            const FVector Front = K + (T - K) * 0.32 + FVector(0., 0.08 * Leg.Size(), 0.);
            AddSupport(Setup, Bone, Moving, Front, T, 0.92 * Setup.AggGeom.SphylElems[0].Radius);
        }
    }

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
            AddSupport(Setup, Pelvis, Moving, Center - Half, Center + Half, 1.22 * Span);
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
    const int32 Hip = Rig.FindBoneIndex(TEXT("thigh_l"));
    const double ThighLength = bLongDrape && Pose.IsValidIndex(Hip)
        ? FVector::Dist(Pose[Knee].GetLocation(), Pose[Hip].GetLocation()) : 0.;
    const bool bWideHem = ThighLength > 0. && Pose.IsValidIndex(Thigh) && HasWideHem(Moving,
        Pose[Knee].GetLocation().Z, (Pose[Hip].GetLocation().X + Pose[Thigh].GetLocation().X) * 0.5, ThighLength);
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
        if (bWideHem)
            SupportHem(*Setup, Rig, Pose, Bone, Moving, ThighLength);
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

static FString PanelLinks(TConstArrayView<FVector3f> Points, TConstArrayView<FIntVector3> Faces,
    TConstArrayView<float> Travel, int32& NumLinks)
{
    NumLinks = 0;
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
    for (const FIntVector3& Face : Faces)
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

    // Start from moving panels with no pin. A matching gradient on a pinned
    // panel within 28 mm identifies the overlap. In the reverse pass extend
    // the same seam over nearby folds that were not nearest to any point
    // on the first pass. Do not attach a new panel by the larger radius.
    constexpr float SeamReach = 2.8f;
    constexpr float FoldReach = 3.6f;
    auto Cell = [](const FVector3f& P)
    {
        return FIntVector(FMath::FloorToInt(P.X / FoldReach), FMath::FloorToInt(P.Y / FoldReach),
                          FMath::FloorToInt(P.Z / FoldReach));
    };
    auto Loose = [&](int32 I)
    {
        const int32 Part = Parent[I];
        return Low[Part] > 0.f && High[Part] >= 0.5f && Travel[I] <= 0.48f;
    };
    auto Supported = [&](int32 I)
    {
        return Low[Parent[I]] == 0.f && Travel[I] > 0.f && Travel[I] < 0.63f;
    };

    FString Result(TEXT("["));
    int32 Comparisons = 0;
    TMap<FIntPoint, int32> Overlaps;
    TArray<int32> First;
    First.Init(INDEX_NONE, Count);
    for (bool bReverse : {false, true})
    {
        if (bReverse && !NumLinks) break;
        TMultiMap<FIntVector, int32> Cells;
        for (int32 I = 0; I < Count; ++I)
            if (bReverse ? Loose(I) : Supported(I))
                Cells.Add(Cell(Points[I]), I);

        for (int32 I = 0; I < Count; ++I)
        {
            if (!(bReverse ? Supported(I) : Loose(I))) continue;
            const FIntVector Base = Cell(Points[I]);
            float Best = FMath::Square(bReverse ? FoldReach : SeamReach);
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
                    if (Sq >= Best || FMath::Abs(Travel[I] - Travel[J]) >= 0.15f) continue;
                    if (bReverse && Overlaps.FindRef(FIntPoint(Parent[J], Parent[I])) < 3) continue;
                    Best = Sq;
                    Match = J;
                }
            }
            if (Match == INDEX_NONE) continue;
            const int32 A = bReverse ? Match : I;
            const int32 B = bReverse ? I : Match;
            if (First[A] == B) continue;
            if (!bReverse)
            {
                First[A] = B;
                ++Overlaps.FindOrAdd(FIntPoint(Parent[A], Parent[B]));
            }
            if (NumLinks++) Result += TEXT(",");
            Result += FString::Printf(TEXT("[%d,%d,%.8f]"), A, B, FMath::Sqrt(Best));
        }
    }
    Result += TEXT("]");
    return Result;
}

#if WITH_DEV_AUTOMATION_TESTS
IMPLEMENT_SIMPLE_AUTOMATION_TEST(FAssDripPanelSeamsTest, "AssDrip.Fabric.PanelSeams",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FAssDripPanelSeamsTest::RunTest(const FString& Parameters)
{
    // One pinned panel, an overlapping free panel and a separate pinned strap.
    const TArray<FVector3f> Points = {
        {0,0,0}, {2,0,0}, {0,2,0}, {0,5,0},
        {2,0,1}, {0,2,1}, {1.6f,0.4f,1}, {1,1,2},
        {0,5,1}, {1,5,1}, {0,6,1}
    };
    const TArray<FIntVector3> Faces = {{0,1,2}, {1,2,3}, {4,5,7}, {4,6,7}, {8,9,10}};
    TArray<float> Weights = {0,0.3f,0.3f,0.3f, 0.3f,0.3f,0.3f,1, 0.3f,0,0};
    int32 Count = 0;
    const FString Links = PanelLinks(Points, Faces, Weights, Count);
    TestEqual(TEXT("Keep the original seams and support the unmatched fold exactly once"),
        Count, 4);
    TestTrue(TEXT("Preserve the fold's original rest distance"), Links.Contains(TEXT("[5,3,3.162")));
    TestFalse(TEXT("Leave adjacent straps independent"), Links.Contains(TEXT(",8,")));
    Weights[3] = 0.55f;
    TestFalse(TEXT("Keep different motion gradients separate"),
        PanelLinks(Points, Faces, Weights, Count).Contains(TEXT("[5,3,")));
    Weights[4] = 0.f;
    TestEqual(TEXT("Do not link independently pinned pieces"), PanelLinks(Points, Faces, Weights, Count), FString(TEXT("[]")));
    return true;
}
#endif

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
    int32 NumLinks = 0;
    const FString Result = PanelLinks(Surface.GetSimPosition3D(), Surface.GetSimIndices3D(),
        Surface.GetWeightMap(TEXT("MaxDistance")), NumLinks);
    if (NumLinks && Result.StartsWith(TEXT("[")))
    {
        const auto Defaults = Graph->FindBaseNode(TEXT("FabricConfig"));
        if (!Defaults || Defaults->GetType() != TEXT("FChaosClothAssetSimulationDefaultConfigNode"))
            return TEXT("Missing cloth defaults");
        auto* Config = static_cast<FChaosClothAssetSimulationDefaultConfigNode*>(Defaults.Get());
        if (!Config->SimulationConfig || !Config->SharedSimulationConfig) return TEXT("Missing cloth configuration");
        // Resolve flexible panel links between frames without catching
        // folds on a moving leg. Leave independently pinned details alone.
        Config->SharedSimulationConfig->SubdivisionCount = 3;
        Config->SimulationConfig->FrictionCoefficient = 0.15f;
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
