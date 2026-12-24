import { cleanup, Clipboard, signal } from "nsh";
import { Button, toast } from "../../ui";

/** Copies a path; the check stays for a second. */
export function CopyPath(props: { path: string; windows: boolean }) {
  const copied = signal(false);
  let timer: number | null = null;
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });
  const copy = async () => {
    const text = props.windows ? props.path.replaceAll("/", "\\") : props.path;
    if ((await Clipboard.writeText(text)) === "failed") return void toast({ type: "error", title: "Failed to copy path" });
    copied.set(true);
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => copied.set(false), 1000);
  };
  return (
    <Button
      variant="ghost-muted"
      size="icon-micro"
      icon={copied() ? "check" : "copy"}
      accessibilityLabel={copied() ? "Copied" : "Copy file path"}
      hint={copied() ? "Copied" : "Copy path"}
      onPress={() => void copy()}
    />
  );
}
