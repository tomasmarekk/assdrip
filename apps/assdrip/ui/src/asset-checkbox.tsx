import { Checkbox, Label } from "@heroui/react";

import { Box, Network, Scissors, Shirt, UserRound } from "lucide-react";
import type { Asset } from "./api";

export function AssetPreview({ asset }: { asset: Asset }) {
  if (asset.kind === "AnimSequence") return null;
  if (asset.thumbnail) {
    return (
      <img
        className="assetPreview"
        loading="lazy"
        decoding="async"
        alt=""
        draggable={false}
        src={"data:image/png;base64," + asset.thumbnail}
      />
    );
  }
  const Icon =
    asset.kind === "Blueprint"
      ? Network
      : asset.kind === "GroomAsset"
        ? Scissors
        : asset.kind === "MetaHumanCharacter"
          ? UserRound
          : asset.kind.endsWith("Mesh")
            ? Box
            : Shirt;
  return (
    <span className="assetPreview" title="No saved preview in this package">
      <Icon />
    </span>
  );
}

export function AssetCheckbox({
  asset,
  name,
  detail,
  selected,
  disabled,
  onChange,
}: {
  asset?: Asset;
  name: string;
  detail: string;
  selected: boolean;
  disabled: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <Checkbox
      className="assetCheckbox"
      isDisabled={disabled}
      isSelected={selected}
      onChange={onChange}
    >
      <Checkbox.Content>
        <Checkbox.Control>
          <Checkbox.Indicator />
        </Checkbox.Control>
        {asset && <AssetPreview asset={asset} />}
        <span className="assetDetails">
          <Label>{name}</Label>
          <small>{detail}</small>
        </span>
      </Checkbox.Content>
    </Checkbox>
  );
}
