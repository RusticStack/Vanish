import { openUrl } from "nsh";
import { toast } from "../ui";

export async function openPrivacyPolicy() {
  const url = "https://github.com/RusticStack/Vanish/blob/main/docs/user/privacy.md";
  const opened = await openUrl(url).catch(() => ({ opened: false }));
  if (!opened.opened) toast({ type: "error", title: "Could not open the privacy policy", description: url });
}
