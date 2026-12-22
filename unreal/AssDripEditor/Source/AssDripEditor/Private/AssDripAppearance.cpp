#include "AssDripCapture.h"
#include "AssetCompilingManager.h"
#include "Engine/SkeletalMesh.h"
#include "Engine/StaticMesh.h"
#include "MeshDescription.h"
#include "GroomAsset.h"
#include "GroomBindingAsset.h"
#include "GroomRBFDeformer.h"
#include "ImageUtils.h"
#include "Misc/Base64.h"
#include "Misc/ObjectThumbnail.h"
#include "ObjectTools.h"
#include "Serialization/MemoryWriter.h"

namespace
{
FString EncodePreview(int32 X, int32 Y, const TArray<FColor>& Pixels)
{
    TArray64<uint8> Png;
    FImageUtils::PNGCompressImageArray(X, Y, Pixels, Png);
    return FBase64::Encode(Png.GetData(), Png.Num());
}

FString SavedPreview(const FAssetData& Asset)
{
    FObjectThumbnail Thumb;
    if (!ThumbnailTools::LoadThumbnailFromPackage(Asset, Thumb)) return {};
    const int32 W = Thumb.GetImageWidth(), H = Thumb.GetImageHeight();
    if (W < 2 || H < 2 || W > 2048 || H > 2048) return {};
    const auto& Bytes = Thumb.GetUncompressedImageData();
    if (Bytes.Num() != W*H*4) return {};
    TArray<FColor> Pixels, Scaled;
    Pixels.SetNumUninitialized(W*H);
    FMemory::Memcpy(Pixels.GetData(), Bytes.GetData(), Bytes.Num());
    const float Ratio = FMath::Min(1.0f, 112.0f / FMath::Max(W,H));
    const int32 X = FMath::Max(1, FMath::RoundToInt(W*Ratio));
    const int32 Y = FMath::Max(1, FMath::RoundToInt(H*Ratio));
    FImageUtils::ImageResize(W, H, Pixels, X, Y, Scaled, true);
    // Some packages contain just the Content Browser's empty checkerboard.
    if (!Scaled.ContainsByPredicate([](FColor P){ return FMath::Max3(P.R,P.G,P.B) > 24; })) return {};
    return EncodePreview(X, Y, Scaled);
}

// A small orthographic clay view works in the NullRHI scan. Never instantiate
// a Blueprint or run its construction script to make a catalog image.
struct FAssetView
{
    static constexpr int32 Size = 112;
    TArray<FColor> Pixels;
    TArray<float> Depth;
    FBox3f Box = FBox3f(ForceInit);
    float Scale = 1.f;

    static FVector3f View(FVector3f P)
    {
        const float D = .36f*P.X + .933f*P.Y;
        return { .933f*P.X - .36f*P.Y, .3f*D - .954f*P.Z, .954f*D + .3f*P.Z };
    }
    bool Frame()
    {
        if (!Box.IsValid) return false;
        const float Width = FMath::Max(Box.GetSize().X,Box.GetSize().Y);
        if (!FMath::IsFinite(Width) || Width < 1.e-6f) return false;
        Scale = (Size - 12) / Width;
        Pixels.Init(FColor(34,37,43), Size*Size);
        Depth.Init(-FLT_MAX, Size*Size);
        return true;
    }
    FVector3f Project(FVector3f P) const
    {
        return (View(P) - Box.GetCenter())*Scale + FVector3f(Size*.5f, Size*.5f, 0);
    }
    void Plot(int32 X, int32 Y, float Z, FColor Color)
    {
        if (X < 0 || X >= Size || Y < 0 || Y >= Size) return;
        const int32 I = Y * Size + X;
        if (Depth[I] < Z) { Pixels[I] = Color; Depth[I] = Z; }
    }
    static FColor Shade(float Value)
    {
        const uint8 V = uint8(FMath::Clamp(Value,55.f,238.f));
        return FColor(V-8,V,V+9);
    }
    FString Mesh(const FMeshDescription* MD)
    {
        if (!MD || MD->Triangles().Num() == 0) return {};
        const auto Positions = MD->GetVertexPositions();
        for (FVertexID V : MD->Vertices().GetElementIDs()) Box += View(Positions[V]);
        if (!Frame()) return {};
        for (FTriangleID T : MD->Triangles().GetElementIDs())
        {
            const auto Ids = MD->GetTriangleVertices(T);
            const auto A = Project(Positions[Ids[0]]), B = Project(Positions[Ids[1]]), C = Project(Positions[Ids[2]]);
            const auto U = B-A, V = C-A;
            auto N = FVector3f::CrossProduct(U,V);
            if (FMath::Abs(N.Z) < 1.e-7f) continue;
            const float Inv = 1.f/N.Z;
            N = N.GetSafeNormal() * FMath::Sign(N.Z);
            const FColor Color = Shade(97.f + 130.f * FVector3f::DotProduct(N, FVector3f(-.42f,-.56f,.71f)));
            const int32 X0 = FMath::CeilToInt(FMath::Min3(A.X,B.X,C.X)), X1 = FMath::FloorToInt(FMath::Max3(A.X,B.X,C.X));
            const int32 Y0 = FMath::CeilToInt(FMath::Min3(A.Y,B.Y,C.Y)), Y1 = FMath::FloorToInt(FMath::Max3(A.Y,B.Y,C.Y));
            for (int32 Y=Y0; Y<=Y1; ++Y)
                for (int32 X=X0; X<=X1; ++X)
                {
                    const float S = ((X-A.X)*V.Y - (Y-A.Y)*V.X)*Inv;
                    const float R = ((Y-A.Y)*U.X - (X-A.X)*U.Y)*Inv;
                    if (S>=0 && R>=0 && S+R<=1) Plot(X,Y,A.Z+S*U.Z+R*V.Z,Color);
                }
        }
        return EncodePreview(Size, Size, Pixels);
    }
    FString Hair(UGroomAsset* Groom)
    {
        if (!Groom || !Groom->CanRebuildFromDescription()) return {};
        const auto& Groups = Groom->GetHairDescriptionGroups().HairGroups;
        for (const auto& Group : Groups)
            for (const auto& P : Group.Strands.StrandsPoints.PointsPosition) Box += View(P);
        if (!Frame()) return {};
        for (const auto& Group : Groups)
        {
            const auto& P = Group.Strands.StrandsPoints.PointsPosition;
            const auto& Counts = Group.Strands.StrandsCurves.CurvesCount;
            int32 Start = 0, I = 0;
            for (int32 N : Counts)
            {
                if (Start > P.Num()-N) return {};
                if (++I % FMath::Max(1, Counts.Num()/4500) == 0)
                    for (int32 J=1; J<N; ++J)
                    {
                        const auto A = Project(P[Start+J-1]), B = Project(P[Start+J]);
                        const int32 Steps = FMath::Max(1, FMath::CeilToInt((B-A).Size()));
                        const FColor Color = Shade(70.f + 96.f*J/N + (I*17)%47);
                        for (int32 K=0; K<=Steps; ++K)
                        {
                            const auto Point = FMath::Lerp(A,B,float(K)/Steps);
                            Plot(int32(Point.X),int32(Point.Y),Point.Z,Color);
                        }
                    }
                Start += N;
            }
        }
        return EncodePreview(Size, Size, Pixels);
    }
};
}

FString UAssDripCapture::PackageThumbnail(const FAssetData& Asset)
{
    if (!Asset.IsValid()) return {};
    const FString Saved = SavedPreview(Asset);
    if (!Saved.IsEmpty()) return Saved;
    const auto Type = Asset.AssetClassPath;
    if (Type == UGroomAsset::StaticClass()->GetClassPathName())
        return FAssetView().Hair(Cast<UGroomAsset>(Asset.GetAsset()));
    if (Type == UStaticMesh::StaticClass()->GetClassPathName())
    {
        if (auto* Mesh = Cast<UStaticMesh>(Asset.GetAsset()))
            return FAssetView().Mesh(Mesh->GetMeshDescription(0));
    }
    if (Type == USkeletalMesh::StaticClass()->GetClassPathName())
    {
        if (auto* Mesh = Cast<USkeletalMesh>(Asset.GetAsset()))
            return FAssetView().Mesh(Mesh->GetMeshDescription(0));
    }
    return {};
}

TArray<uint8> UAssDripCapture::PreviewStrands(UGroomBindingAsset* Binding, int32 Budget)
{
    if (!Binding || !IsInGameThread() || Budget < 1 || Budget > 24000) return {};
    UGroomAsset* Groom = Binding->GetGroom();
    if (!Groom || !Groom->CanRebuildFromDescription() || !Binding->GetTargetSkeletalMesh()) return {};
    FAssetCompilingManager::Get().FinishCompilationForObjects({
        Binding->GetSourceSkeletalMesh(), Binding->GetTargetSkeletalMesh(), Groom, Binding });
    if (Binding->GetSourceSkeletalMesh())
    {
        if (!Binding->HasValidTarget() || Groom->GetHairGroupsPlatformData().IsEmpty()) return {};
        // The preview binding maps the common groom head onto this specific face.
        // Never bake back into the original groom, cards or shared static meshes.
        UGroomAsset* Copy = DuplicateObject<UGroomAsset>(Groom, GetTransientPackage());
        Copy->GetHairGroupsCards().Reset();
        Copy->GetHairGroupsMeshes().Reset();
        bool bDecimated = false;
        for (auto& Group : Copy->GetHairGroupsInterpolation())
        {
            auto& Settings = Group.DecimationSettings;
            bDecimated |= Settings.CurveDecimation != 1.f || Settings.VertexDecimation != 1.f;
            Settings.CurveDecimation = Settings.VertexDecimation = 1.f;
        }
        if (bDecimated)
        {
            Binding = DuplicateObject<UGroomBindingAsset>(Binding, GetTransientPackage());
            Binding->SetGroom(Copy);
            FPropertyChangedEvent Changed(FHairDecimationSettings::StaticStruct()->FindPropertyByName(
                GET_MEMBER_NAME_CHECKED(FHairDecimationSettings, CurveDecimation)));
            Copy->PostEditChangeProperty(Changed);
            FAssetCompilingManager::Get().FinishCompilationForObjects({Copy, Binding});
        }
        FGroomRBFDeformer().GetRBFDeformedGroomAsset(Binding->GetGroom(), Binding, nullptr, 0.f, Copy);
        Groom = Copy;
    }

    const auto& Groups = Groom->GetHairDescriptionGroups().HairGroups;
    int64 Total = 0;
    for (const auto& Group : Groups) Total += Group.Strands.StrandsCurves.Num();
    if (Total == 0) return {};
    TArray<uint8> Bytes;
    FMemoryWriter Writer(Bytes);
    int64 Accumulator = 0;
    for (const auto& Group : Groups)
    {
        const auto& Curves = Group.Strands.StrandsCurves;
        const auto& Positions = Group.Strands.StrandsPoints.PointsPosition;
        // Raw description offsets are populated later by the runtime groom builder.
        int32 Offset = 0;
        for (const int32 N : Curves.CurvesCount)
        {
            const int32 Start = Offset;
            if (Start > Positions.Num() - N) return {};
            Offset += N;
            // Sample across all groups, maintaining relative density.
            Accumulator += FMath::Min<int64>(Total, Budget);
            if (Accumulator < Total) continue;
            Accumulator -= Total;
            if (N < 2) continue;
            uint8 Count = FMath::Min(N, 20);
            Writer << Count;
            for (int32 J = 0; J < Count; ++J)
            {
                const auto& P = Positions[Start + (J*(N-1) + (Count-1)/2)/(Count-1)];
                if (P.ContainsNaN()) return {};
                float X = P.X * 0.01f, Y = P.Z * 0.01f, Z = P.Y * 0.01f;
                Writer << X << Y << Z;
            }
        }
    }
    return Bytes;
}
