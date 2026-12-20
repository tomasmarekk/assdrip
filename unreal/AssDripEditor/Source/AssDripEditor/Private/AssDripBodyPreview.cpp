#include "AssDripCapture.h"
#include "MetaHumanCharacterEditorSubsystem.h"
#include "MetaHumanRigEvaluatedState.h"
#include "Misc/Base64.h"
#include "Serialization/MemoryWriter.h"

FString UAssDripCapture::PreviewBody(UMetaHumanCharacter* Character)
{
    auto* Editor = UMetaHumanCharacterEditorSubsystem::Get();
    if (!Editor || !IsValid(Character) || !Editor->IsObjectAddedForEditing(Character))
        return {};

    const auto Body = Editor->GetBodyState(Character);
    const auto Torso = Body->GetVerticesAndVertexNormals();
    TArray<int32> BodyIndices = Body->GetTrianglesIndices();

    // Private display buffer. The authoritative Full Body is captured separately.
    TArray<uint8> Bytes;
    FMemoryWriter Out(Bytes);
    uint32 Version = 2;
    Out << Version;
    auto Append = [&Out](const TArray<FVector3f>& Points, const TArray<int32>& Indices)
    {
        if (Points.IsEmpty() || Indices.IsEmpty() || Indices.Num() % 3 != 0)
            return false;
        int32 N = Points.Num(), Count = Indices.Num();
        Out << N << Count;
        for (const FVector3f& P : Points)
        {
            if (P.ContainsNaN()) return false;
            FVector3f V = P * 0.01f;
            Out << V.X << V.Y << V.Z;
        }
        for (int32 I : Indices)
        {
            if (!Points.IsValidIndex(I)) return false;
            Out << I;
        }
        return !Out.IsError();
    };
    if (!Append(Torso.Vertices, BodyIndices))
        return {};
    return FBase64::Encode(Bytes);
}
