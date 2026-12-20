import { Checkbox, Label } from "@heroui/react";

export function AssetCheckbox({
  name,
  detail,
  selected,
  disabled,
  onChange,
}: {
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
        <span className="assetDetails">
          <Label>{name}</Label>
          <small>{detail}</small>
        </span>
      </Checkbox.Content>
    </Checkbox>
  );
}
