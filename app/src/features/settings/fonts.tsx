// A font's row: its family, its size, and a line of text in it.
import { signal, Text, View } from "nsh";
import type { InstalledFont } from "vanish-native";
import { deviceDefaults, setSetting, setting } from "../../shell/api";
import { Combobox, Select, type Option } from "../../ui";
import type { Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { SettingRow } from "./row";
import { settingsData } from "./source";

type FamilyKey = "fontFamilySans" | "fontFamilyComposer" | "fontFamilyCode" | "fontFamilyTerminal";
type SizeKey = "fontSizePrompt" | "fontSizeCode" | "fontSizeTerminal";

// Read once, when a page that offers fonts opens.
const installed = signal<readonly InstalledFont[] | null>(null);
let asked = false;

function installedFonts() {
  if (!asked) {
    asked = true;
    settingsData().Fonts.installed().then(installed.set, (error) => {
      asked = false;
      console.warn("the installed fonts could not be read", error);
      installed.set([]);
    });
  }
  return installed();
}

export interface FontSize {
  key: SizeKey;
  min: number;
  max: number;
}

export function FontRow(props: { entry: Entry; family: FamilyKey; size?: FontSize; monospace?: boolean; fallback: string; sample: string }) {
  const { entry, family, size } = props;
  const sizeChanged = () => size !== undefined && setting(size.key) !== deviceDefaults[size.key];
  const bound: Bound = {
    value: () => setting(family),
    changed: () => setting(family) !== "" || sizeChanged(),
    set: (value) => setSetting(family, value as string),
    reset: () => {
      setSetting(family, "");
      if (size) setSetting(size.key, deviceDefaults[size.key]);
    },
    locked: () => false,
    server: () => null,
    kept: "device",
  };
  const options = (): Option[] => {
    const fonts = (installedFonts() ?? []).filter((font) => !props.monospace || font.monospace);
    const chosen = setting(family);
    const names = fonts.map((font) => font.family);
    // A font that was removed from the computer stays the choice until another is made.
    if (chosen && !names.includes(chosen)) names.unshift(chosen);
    return [{ value: "", label: `Default (${props.fallback})` }, ...names.map((name) => ({ value: name, label: name }))];
  };
  const sizes = size ? Array.from({ length: size.max - size.min + 1 }, (_, index) => String(size.min + index)) : [];
  return (
    <SettingRow
      entry={entry}
      bound={bound}
      below={
        <Text
          class="line-clamp-2 text-muted-foreground"
          style={{ fontFamily: setting(family) || (props.monospace ? "Consolas" : "Inter"), fontSize: size ? setting(size.key) : 14 }}
          accessibilityLabel={`Sample of the ${entry.title.toLowerCase()}`}
        >
          {props.sample}
        </Text>
      }
    >
      <View class="flex-row items-center gap-2">
        <Combobox
          class="w-56"
          accessibilityLabel={`${entry.title} family`}
          loading={installedFonts() === null}
          empty={props.monospace ? "No monospace font has this name" : "No installed font has this name"}
          options={options()}
          value={setting(family)}
          onChange={(value) => setSetting(family, value ?? "")}
        />
        {size ? (
          <Select
            class="w-22 min-w-22"
            accessibilityLabel={`${entry.title} size`}
            options={sizes.map((value) => ({ value, label: `${value} px` }))}
            value={String(setting(size.key))}
            onChange={(value) => setSetting(size.key, Number(value))}
          />
        ) : null}
      </View>
    </SettingRow>
  );
}
