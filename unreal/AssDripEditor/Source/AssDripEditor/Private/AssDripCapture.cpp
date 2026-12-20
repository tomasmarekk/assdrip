#include "AssDripCapture.h"
#include "Engine/SkeletalMesh.h"
#include "Animation/Skeleton.h"
#include "MeshDescription.h"
#include "RHIFeatureLevel.h"
#include "SkeletalMeshAttributes.h"
#include "Serialization/MemoryWriter.h"
#include "Serialization/JsonSerializer.h"
#include "Misc/FileHelper.h"
#include "HAL/FileManager.h"
#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"
#endif

IMPLEMENT_MODULE(FDefaultModuleImpl, AssDripEditor)

namespace
{
    const FString WorkingRoot = TEXT("/Game/AssDripLab/");

    FVector3f ToD(const FVector3f& P)
    {
        return { P.X, P.Z, P.Y };
    }

    // Work in the converted winding and UV space. Only replace a missing
    // attribute in the outgoing corner. Never commit changes to the mesh.
    bool RecoverBasis(const FVector3d& Edge1, const FVector3d& Edge2,
        const FVector2d& D1, const FVector2d& D2, FVector3f& N, FVector3f& X, float& Sign)
    {
        if (Edge1.ContainsNaN() || Edge2.ContainsNaN() || D1.ContainsNaN() || D2.ContainsNaN() ||
            N.ContainsNaN() || X.ContainsNaN() || !FMath::IsFinite(Sign)) return false;
        FVector3d Normal(N);
        if (Normal.IsNearlyZero()) Normal = FVector3d::CrossProduct(Edge1, Edge2).GetSafeNormal(1.e-24);
        if (Normal.IsNearlyZero()) return false;
        const double Det = D1.X * D2.Y - D1.Y * D2.X;
        const bool HasUV = FMath::Abs(Det) > 1.e-16;
        FVector3d Tangent(X);
        if (Tangent.IsNearlyZero() && HasUV)
            Tangent = (Edge1 * D2.Y - Edge2 * D1.Y) / Det;
        Tangent -= Normal * FVector3d::DotProduct(Tangent, Normal);
        if (!Tangent.Normalize(1.e-24)) return false;
        if (FMath::Abs(Sign) != 1.f)
        {
            if (!HasUV) return false;
            const auto Bitangent = (Edge2 * D1.X - Edge1 * D2.X) / Det;
            const double Orientation = FVector3d::DotProduct(FVector3d::CrossProduct(Normal, Tangent), Bitangent);
            if (FMath::Abs(Orientation) < 1.e-12) return false;
            Sign = Orientation < 0. ? -1.f : 1.f;
        }
        N = FVector3f(Normal);
        X = FVector3f(Tangent);
        return !N.ContainsNaN() && !X.ContainsNaN() && N.IsNormalized() && X.IsNormalized() &&
            FMath::Abs(FVector3f::DotProduct(N,X)) < 1.e-4f;
    }

    // Unreal stores row vectors. Transpose, swap Y/Z on both axes, convert translations only.
    TArray<TSharedPtr<FJsonValue>> ToMatrix(const FMatrix& M)
    {
        constexpr int32 Axis[] = {0, 2, 1, 3};
        TArray<TSharedPtr<FJsonValue>> Values;
        for (int32 Row = 0; Row < 4; ++Row)
        {
            for (int32 Col = 0; Col < 4; ++Col)
            {
                const double Scale = Col == 3 && Row != 3 ? 0.01 : 1.0;
                Values.Add(MakeShared<FJsonValueNumber>(M.M[Axis[Col]][Axis[Row]] * Scale));
            }
        }
        return Values;
    }
}

#if WITH_DEV_AUTOMATION_TESTS
IMPLEMENT_SIMPLE_AUTOMATION_TEST(FAssDripBasisTest, "AssDrip.Capture.CornerBasis",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)
bool FAssDripBasisTest::RunTest(const FString& Parameters)
{
    const FVector3d E1(1,0,0), E2(0,1,0);
    const FVector2d U(1,0), V(0,1);
    FVector3f N(0,0,1), X(0,0,0);
    float Sign = 0.f;
    TestTrue(TEXT("Derive tangent from mirrored UVs"), RecoverBasis(E1,E2,-U,V,N,X,Sign));
    TestTrue(TEXT("Winding and handedness"), N.Z == 1.f && X.X == -1.f && Sign == -1.f);
    N = X = FVector3f::ZeroVector;
    Sign = 0.f;
    TestTrue(TEXT("Complete missing basis"), RecoverBasis(E1,E2,U,V,N,X,Sign));
    TestTrue(TEXT("Standard frame"), N.Z == 1.f && X.X == 1.f && Sign == 1.f);
    N = X = FVector3f::ZeroVector;
    TestFalse(TEXT("Collapsed triangle"), RecoverBasis(E1,E1,U,V,N,X,Sign));
    TestFalse(TEXT("No UV gradient"), RecoverBasis(E1,E2,U,U,N,X,Sign));
    return true;
}
#endif

bool UAssDripCapture::IsShaderModel6Active()
{
    return GMaxRHIFeatureLevel >= ERHIFeatureLevel::SM6;
}

bool UAssDripCapture::AssignWorkingSkeleton(USkeletalMesh* Mesh, USkeleton* Skeleton)
{
    if (!Mesh || !Skeleton || !Mesh->GetSkeleton() ||
        !Mesh->GetPathName().StartsWith(WorkingRoot) || !Skeleton->GetPathName().StartsWith(WorkingRoot) ||
        !Mesh->GetName().EndsWith(TEXT("_FullBody"))) return false;

    const auto& Original = Mesh->GetSkeleton()->GetReferenceSkeleton();
    const auto& Copy = Skeleton->GetReferenceSkeleton();
    if (Original.GetRawBoneNum() != Copy.GetRawBoneNum()) return false;
    for (int32 I = 0; I < Original.GetRawBoneNum(); ++I)
    {
        if (Original.GetBoneName(I) != Copy.GetBoneName(I) ||
            Original.GetParentIndex(I) != Copy.GetParentIndex(I) ||
            !Original.GetRawRefBonePose()[I].Equals(Copy.GetRawRefBonePose()[I])) return false;
    }
    Mesh->Modify();
    Mesh->SetSkeleton(Skeleton);
    Mesh->MarkPackageDirty();
    return true;
}

FString UAssDripCapture::CaptureBody(USkeletalMesh* Mesh, const FString& CaptureId)
{
    FGuid Guid;
    if (!FGuid::ParseExact(CaptureId, EGuidFormats::Digits, Guid) || CaptureId != Guid.ToString(EGuidFormats::Digits).ToLower())
        return TEXT("Invalid capture id");
    if (!Mesh || !Mesh->GetSkeleton() || !Mesh->GetPathName().StartsWith(TEXT("/Game/")) ||
        !Mesh->GetSkeleton()->GetPathName().StartsWith(TEXT("/Game/")))
        return TEXT("Use a Full Body and its working skeleton in /Game");
    const FString Folder = FPaths::ProjectSavedDir() / TEXT("AssDrip/Captures") / CaptureId;
    if (IFileManager::Get().DirectoryExists(*Folder)) return TEXT("Capture already exists");

    const FMeshDescription* MD = Mesh->GetMeshDescription(0);
    if (!MD) return TEXT("LOD0 has no source mesh description");
    const FSkeletalMeshConstAttributes A(*MD);
    const auto Points = MD->GetVertexPositions();
    const auto Normals = A.GetVertexInstanceNormals();
    const auto Tangents = A.GetVertexInstanceTangents();
    const auto Signs = A.GetVertexInstanceBinormalSigns();
    const auto UVs = A.GetVertexInstanceUVs();
    const auto Weights = A.GetVertexSkinWeights();
    if (!Normals.IsValid() || !Tangents.IsValid() || !Signs.IsValid() || !UVs.IsValid() || !Weights.IsValid())
        return TEXT("Missing LOD0 corner attributes or skin weights");
    const FReferenceSkeleton& Rig = Mesh->GetRefSkeleton();
    const int32 V = MD->Vertices().Num(), F = MD->Triangles().Num(), U = UVs.GetNumChannels();
    const int32 S = MD->PolygonGroups().Num(), B = Rig.GetRawBoneNum();
    if (V < 3 || V > 5000000 || F < 1 || F > 5000000 || S < 1 || S > 32 || U < 1 || U > 4 || B < 1 || B > 65535)
        return FString::Printf(TEXT("Unsupported LOD0 dimensions V=%d F=%d U=%d S=%d B=%d"), V, F, U, S, B);

    TArray<FMatrix> Bind;
    TArray<TSharedPtr<FJsonValue>> Bones;
    for (int32 I = 0; I < B; ++I)
    {
        const auto& Info = Rig.GetRawRefBoneInfo()[I];
        const int32 P = Info.ParentIndex;
        if (P >= I || (I == 0 ? P != -1 : P < 0)) return TEXT("Invalid bone hierarchy");
        const auto Local = Rig.GetRawRefBonePose()[I].ToMatrixWithScale();
        Bind.Add(P < 0 ? Local : Local * Bind[P]);
        auto Bone = MakeShared<FJsonObject>();
        Bone->SetStringField(TEXT("name"), Info.Name.ToString());
        Bone->SetNumberField(TEXT("parent"), P);
        Bone->SetArrayField(TEXT("bind_component"), ToMatrix(Bind.Last()));
        Bones.Add(MakeShared<FJsonValueObject>(Bone));
    }
    const int32 Left = Rig.FindRawBoneIndex(TEXT("hand_l")), Right = Rig.FindRawBoneIndex(TEXT("hand_r"));
    const int32 Ball = Rig.FindRawBoneIndex(TEXT("ball_l")), Foot = Rig.FindRawBoneIndex(TEXT("foot_l"));
    if (Left < 0 || Right < 0 || Ball < 0 || Foot < 0 ||
        Bind[Left].GetOrigin().X <= Bind[Right].GetOrigin().X || Bind[Ball].GetOrigin().Y <= Bind[Foot].GetOrigin().Y)
        return TEXT("Confirm mesh orientation. Expected anatomical left +X and forward +Y");

    TMap<FVertexID,int32> Dense;
    TMap<FPolygonGroupID,int32> Slots;
    TArray<int32> Offsets{0};
    TArray<UE::AnimationCore::FBoneWeight> Influences;
    TArray<uint8> Mapping;
    FMemoryWriter Map(Mapping);
    for (auto Key : MD->PolygonGroups().GetElementIDs())
    {
        int32 Index = Key.GetValue();
        Map << Index;
        Slots.Add(Key, Slots.Num());
    }
    for (auto Id : MD->Vertices().GetElementIDs())
    {
        int32 Index = Id.GetValue();
        Map << Index;
        Dense.Add(Id, Dense.Num());
        TArray<UE::AnimationCore::FBoneWeight, TInlineAllocator<16>> Row;
        double Sum = 0;
        for (auto Weight : Weights.Get(Id))
        {
            if (Weight.GetBoneIndex() >= B || !Weight.GetRawWeight()) return TEXT("Invalid raw weight");
            Row.Add(Weight);
            Sum += Weight.GetWeight();
        }
        if (Row.Num() > 64 || FMath::Abs(Sum - 1.) > 1e-5)
            return FString::Printf(TEXT("Weight sum %.9f at vertex %d with %d influences"), Sum, Index, Row.Num());
        Row.Sort([](const auto& L, const auto& R){ return L.GetBoneIndex() < R.GetBoneIndex(); });
        Influences.Append(Row);
        Offsets.Add(Influences.Num());
    }

    TArray<uint8> Data;
    FMemoryWriter Out(Data);
    auto Int = [&Out](int32 X){ Out << X; };
    auto Single = [&Out](float X){ Out << X; };
    auto Double = [&Out](double X){ Out << X; };
    Int(0x314d4441); Int(V); Int(F); Int(U); Int(S); Int(B); Int(Influences.Num()); Int(0);
    for (auto Id : MD->Vertices().GetElementIDs())
    {
        const auto P = ToD(Points[Id]);
        Double(P.X * 0.01); Double(P.Y * 0.01); Double(P.Z * 0.01);
    }
    // Determine the source winding once from the majority of non-degenerate triangles.
    int32 RecoveredCorners = 0;
    int32 Vote = 0;
    for (auto T : MD->Triangles().GetElementIDs())
    {
        const auto C = MD->GetTriangleVertexInstances(T);
        const auto P = [&](int32 I){ return ToD(Points[MD->GetVertexInstanceVertex(C[I])]); };
        const auto Cross = FVector3f::CrossProduct(P(1)-P(0), P(2)-P(0));
        const auto N = Normals[C[0]] + Normals[C[1]] + Normals[C[2]];
        const float Dot = FVector3f::DotProduct(Cross, ToD(N));
        if (FMath::Abs(Dot) > 1.e-10f) Vote += Dot > 0 ? 1 : -1;
    }
    if (FMath::Abs(Vote) < F / 2) return TEXT("Indeterminate face orientation");
    const int32 Order[] = {0, Vote > 0 ? 1 : 2, Vote > 0 ? 2 : 1};
    for (auto T : MD->Triangles().GetElementIDs())
    {
        int32 Index = T.GetValue();
        Map << Index;
        const auto C = MD->GetTriangleVertexInstances(T);
        for (int32 K : Order)
        {
            Index = C[K].GetValue();
            Map << Index;
            Int(Dense.FindChecked(MD->GetVertexInstanceVertex(C[K])));
        }
        Int(Slots.FindChecked(MD->GetTrianglePolygonGroup(T)));
    }
    for (auto T : MD->Triangles().GetElementIDs())
    {
        const auto C = MD->GetTriangleVertexInstances(T);
        for (int32 K : Order)
        {
            const auto I = C[K];
            if (Normals[I].ContainsNaN() || Tangents[I].ContainsNaN() || !FMath::IsFinite(Signs[I]))
                return FString::Printf(TEXT("Non-finite basis at corner %d"), I.GetValue());
            FVector3f N = ToD(Normals[I]).GetSafeNormal();
            const auto Raw = ToD(Tangents[I]);
            FVector3f X = (Raw - N * FVector3f::DotProduct(Raw,N)).GetSafeNormal();
            float Sign = -Signs[I];
            if (N.IsNearlyZero() || X.IsNearlyZero() || FMath::Abs(Sign) != 1.f ||
                FMath::Abs(FVector3f::DotProduct(N,X)) >= 1.e-4f)
            {
                const auto FromFace = [&](FTriangleID Face)
                {
                    const auto Corners = MD->GetTriangleVertexInstances(Face);
                    const auto P = [&](int32 J){ return FVector3d(ToD(Points[MD->GetVertexInstanceVertex(Corners[Order[J]])])); };
                    const auto UV = [&](int32 J){ return FVector2d(UVs.Get(Corners[Order[J]], 0)); };
                    return RecoverBasis(P(1)-P(0), P(2)-P(0), UV(1)-UV(0), UV(2)-UV(0), N, X, Sign);
                };
                bool Recovered = FromFace(T);
                if (!Recovered)
                {
                    // Ignore other UV islands, other materials and hard edges.
                    for (auto Other : MD->GetVertexVertexInstances(MD->GetVertexInstanceVertex(I)))
                    {
                        if (UVs.Get(Other,0) != UVs.Get(I,0)) continue;
                        const FVector3f Neighbor = ToD(Normals[Other]).GetSafeNormal();
                        if (!N.IsNearlyZero() && FVector3f::DotProduct(N,Neighbor) < 0.99f) continue;
                        for (auto Face : MD->GetVertexInstanceConnectedTriangles(Other))
                        {
                            if (Face != T && MD->GetTrianglePolygonGroup(Face) == MD->GetTrianglePolygonGroup(T) && FromFace(Face))
                            {
                                Recovered = true;
                                break;
                            }
                        }
                        if (Recovered) break;
                    }
                }
                if (!Recovered) return FString::Printf(TEXT("No valid tangent at corner %d"), I.GetValue());
                ++RecoveredCorners;
            }
            Single(N.X); Single(N.Y); Single(N.Z); Single(X.X); Single(X.Y); Single(X.Z);
            Single(Sign);
            for (int32 J = 0; J < U; ++J)
            {
                auto UV = UVs.Get(I, J);
                Single(UV.X); Single(UV.Y);
            }
        }
    }
    for (int32 Index : Offsets) Int(Index);
    for (auto Weight : Influences) { Int(Weight.GetBoneIndex()); Single(Weight.GetWeight()); }
    auto Info = MakeShared<FJsonObject>();
    Info->SetArrayField(TEXT("bone_table"), Bones);
    Info->SetNumberField(TEXT("recovered_corners"), RecoveredCorners);
    Info->SetStringField(TEXT("source_mesh"), Mesh->GetPathName());
    Info->SetStringField(TEXT("source_skeleton"), Mesh->GetSkeleton()->GetPathName());
    FString Json;
    const auto Writer = TJsonWriterFactory<>::Create(&Json);
    if (!FJsonSerializer::Serialize(Info, Writer) || !IFileManager::Get().MakeDirectory(*Folder,true) ||
        !FFileHelper::SaveArrayToFile(Data, *(Folder / TEXT("body.admesh"))) ||
        !FFileHelper::SaveArrayToFile(Mapping, *(Folder / TEXT("indices.bin"))) ||
        !FFileHelper::SaveStringToFile(Json, *(Folder / TEXT("native.json")), FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM))
        return TEXT("Cannot save capture");
    return FString();
}
