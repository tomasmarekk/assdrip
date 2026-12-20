import {
  Button,
  Input,
  Label,
  Select,
  ListBox,
  TextField,
  NumberField,
} from "@heroui/react";
import { useState } from "react";
import { FolderOpen, UserRoundPlus } from "lucide-react";
import { pick, type Action } from "./api";

export type Options = { installation: string; names: string[] };
const sizes = [
  ["Height", 140, 210],
  ["Chest", 65, 155],
  ["Waist", 50, 145],
  ["Hip", 65, 155],
] as const;
export function Character({
  options,
  busy,
  run,
  name,
  refit,
  back,
}: {
  options?: Options;
  busy: boolean;
  run: (a: Action) => void;
  name: string;
  refit: boolean;
  back: () => void;
}) {
  const [title, rename] = useState(name);
  const [choice, choose] = useState("");
  const [measurements, measure] = useState<Record<string, number>>({});
  const preset = options?.names.includes(choice) ? choice : options?.names[0];
  return (
    <div className="stack">
      <div className="row between">
        <small>
          {options
            ? options.names.length + " local presets"
            : "Locate your Unreal Engine installation"}
        </small>
        <Button
          size="sm"
          isDisabled={busy}
          variant="secondary"
          onPress={async () => {
            const installation = await pick("engine");
            if (installation) run({ type: "presets", installation });
          }}
        >
          <FolderOpen />
          Choose engine
        </Button>
      </div>
      {options && <small>{options.installation}</small>}
      {options && preset && (
        <>
          <Select fullWidth value={preset} onChange={(v) => choose(String(v))}>
            <Label>MetaHuman preset</Label>
            <Select.Trigger>
              <Select.Value />
              <Select.Indicator />
            </Select.Trigger>
            <Select.Popover>
              <ListBox>
                {options.names.map((n) => (
                  <ListBox.Item key={n} id={n} textValue={n}>
                    {n}
                    <ListBox.ItemIndicator />
                  </ListBox.Item>
                ))}
              </ListBox>
            </Select.Popover>
          </Select>
          <TextField value={title} onChange={rename}>
            <Label>Character name</Label>
            <Input placeholder={preset} />
          </TextField>
          <h3>Body measurements</h3>
          <p>
            Leave fields empty to keep the preset proportions. Unreal will fit
            your targets on a character copy.
          </p>
          <div className="bodyMeasures">
            {sizes.map(([label, min, max]) => (
              <NumberField
                key={label}
                step={0.5}
                minValue={min}
                maxValue={max}
                onChange={(v) =>
                  measure((prev) => {
                    const values = { ...prev };
                    if (Number.isFinite(v)) values[label] = v;
                    else delete values[label];
                    return values;
                  })
                }
              >
                <Label>{label} (cm)</Label>
                <NumberField.Group>
                  <NumberField.DecrementButton />
                  <NumberField.Input placeholder="Preset" />
                  <NumberField.IncrementButton />
                </NumberField.Group>
              </NumberField>
            ))}
          </div>
          <small>
            Uses the local Unreal Editor in a separate project. The first launch
            may take several minutes.
          </small>
          <Button
            isDisabled={busy}
            onPress={() =>
              run({
                type: "capture",
                refit,
                request: { preset, measurements, name: title.trim() || preset },
              })
            }
          >
            <UserRoundPlus />
            {refit ? "Create and fit wardrobe to" : "Create"}{" "}
            {title.trim() || preset}
          </Button>
        </>
      )}
      <Button variant="ghost" isDisabled={busy} onPress={back}>
        Back to my characters
      </Button>
    </div>
  );
}
