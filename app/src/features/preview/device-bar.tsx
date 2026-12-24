// The bar of a page that does not fill its panel: a device, or any width and height.
import { View } from "nsh";
import type { BrowserSize } from "vanish-native";
import { PageSizeFields, pageSizeOf, pageSizeOption, pageSizeOptions, turnedPage } from "../../shell/api";
import { Button, Select } from "../../ui";

export function DeviceBar(props: {
  size: BrowserSize;
  /** Width by height while the shape is kept. */
  ratio: number | null;
  onRatio: (ratio: number | null) => void;
  onChange: (size: BrowserSize) => void;
  onClose: () => void;
}) {
  const shape = (size: BrowserSize) => (props.ratio === null ? null : size.width / size.height);
  const change = (size: BrowserSize) => {
    const ratio = shape(size);
    props.onChange(size);
    props.onRatio(ratio);
  };
  return (
    <View class="h-9.5 flex-row items-center gap-1 border-b border-border px-2" role="toolbar" accessibilityLabel="Browser device toolbar">
      <Select
        class="min-w-24 max-w-40 flex-1"
        size="compact"
        variant="ghost"
        accessibilityLabel="Browser device preset"
        options={pageSizeOptions}
        value={pageSizeOption(props.size)}
        onChange={(option) => change(pageSizeOf(option, props.size))}
      />
      <PageSizeFields size={props.size} name="Viewport" ratio={props.ratio} onChange={(size) => props.onChange(size)} />
      <Button
        variant="ghost"
        size="icon-xs"
        icon={props.ratio === null ? "unlink" : "link"}
        accessibilityLabel={props.ratio === null ? "Lock viewport aspect ratio" : "Unlock viewport aspect ratio"}
        hint={props.ratio === null ? "Lock aspect ratio" : "Unlock aspect ratio"}
        selected={props.ratio !== null}
        onPress={() => props.onRatio(props.ratio === null ? props.size.width / props.size.height : null)}
      />
      <Button variant="ghost" size="icon-xs" icon="rotate-cw" accessibilityLabel="Rotate viewport" hint="Rotate" onPress={() => change(turnedPage(props.size))} />
      <View class="flex-1" />
      <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close device toolbar" hint="Fill the panel" onPress={() => props.onClose()} />
    </View>
  );
}
