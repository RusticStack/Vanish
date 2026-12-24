// How far each account is into the limits of its plan, as its own program reports them.
import { cleanup, signal, Text, View } from "nsh";
import { attempt, confirm, setting, timeAgo } from "../../shell/api";
import { Badge, Button, cx, Icon, ProviderIcon, toast } from "../../ui";
import { usage, type UsageLimitAccount, type UsageLimits, type UsageLimitWindow } from "./data";
import { openPage } from "./open";
import { duration, evenPercent, pace, paceWords, plural, providerOf, resets } from "./words";

const barColors = { calm: "bg-primary", high: "bg-warning", full: "bg-destructive" };

function Window(props: { window: UsageLimitWindow; now: number; account: string }) {
  const used = () => Math.max(0, Math.min(100, props.window.usedPercent));
  const shown = () => (setting("usageLimitsShowUsed") ? used() : 100 - used());
  const words = () => `${Math.round(shown())}% ${setting("usageLimitsShowUsed") ? "used" : "left"}`;
  const tone = () => (used() >= 90 ? "full" : used() >= 75 ? "high" : "calm");
  const even = () => {
    const part = evenPercent(props.window, props.now);
    return part === null ? null : setting("usageLimitsShowUsed") ? part : 100 - part;
  };
  const speed = () => pace(props.window, props.now);
  const about = () => [resets(props.window, props.now), speed() && used() > 0 ? paceWords[speed()!] : null].filter(Boolean).join(" · ");
  return (
    <View class="gap-1.5" role="group" accessibilityLabel={`${props.account}, ${props.window.label}: ${words()}. ${about()}`}>
      <View class="flex-row items-baseline gap-3">
        <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.window.label}</Text>
        <Text class="text-sm font-medium text-foreground tabular-nums">{words()}</Text>
      </View>
      <View class="h-1.5 rounded-full bg-input" accessibilityElementsHidden>
        <View class={cx("h-1.5 rounded-full", barColors[tone()])} style={{ width: `${shown()}%` }} />
        {/* Where even use would be by now. */}
        <If when={even() !== null}>
          <View class="absolute -top-0.5 h-2.5 w-0.5 rounded-full bg-muted-foreground" style={{ left: `${even()!}%` }} />
        </If>
      </View>
      <If when={about()}>
        <Text class="text-xs text-muted-foreground">{about()}</Text>
      </If>
    </View>
  );
}

function Resets(props: { account: UsageLimitAccount; now: number }) {
  const saving = signal(false);
  const use = async () => {
    const { server, instance } = props.account;
    if (!server || !instance) return;
    const sure = await confirm({
      title: `Use a reset for ${props.account.name}?`,
      description: "This redeems one credit on your account and clears the current rate-limit windows. It cannot be undone.",
      confirmLabel: "Use reset",
    });
    if (!sure) return;
    saving.set(true);
    await attempt("The reset was not used", usage.useReset(server, instance).then((said) => toast({ type: "info", title: said })));
    saving.set(false);
  };
  const until = () => (props.account.resetsExpireAt && props.account.resetsExpireAt > props.now ? `The next one expires in ${duration(props.account.resetsExpireAt - props.now)}` : null);
  return (
    <View class="flex-row items-center gap-3 border-t border-border pt-3">
      <View class="min-w-0 flex-1">
        <Text class="text-sm text-foreground">{`${plural(props.account.resets, "reset")} banked`}</Text>
        <If when={until()}>{(text) => <Text class="text-xs text-muted-foreground">{text()}</Text>}</If>
      </View>
      <Button size="xs" variant="outline" label="Use reset" loading={saving()} onPress={() => void use()} />
    </View>
  );
}

function Account(props: { account: UsageLimitAccount; now: number; servers: number }) {
  const saving = signal(false);
  const allow = async () => {
    const { server, instance } = props.account;
    if (!server || !instance) return;
    saving.set(true);
    await attempt("Could not save usage access", usage.allow(server, instance, true));
    saving.set(false);
  };
  const about = () => [props.servers > 1 ? props.account.servers.join(", ") : null, props.account.windows.length > 0 ? `Checked ${timeAgo(props.account.checkedAt, props.now)}` : null].filter(Boolean).join(" · ");
  return (
    <View class="gap-4 rounded-2xl border border-border bg-card p-4" role="group" accessibilityLabel={props.account.name}>
      <View class="flex-row items-center gap-2">
        <If when={providerOf(props.account.driver)} else={<Icon name="gauge" />}>
          {(provider) => <ProviderIcon provider={provider()} />}
        </If>
        <Text class="min-w-0 shrink truncate text-sm font-medium text-foreground" role="header">
          {props.account.name}
        </Text>
        <If when={props.account.color}>{(color) => <View class="size-2 shrink-0 rounded-full" style={{ backgroundColor: color() }} />}</If>
        <If when={props.account.plan}>{(plan) => <Badge variant="secondary" label={plan()} />}</If>
        <Text class="min-w-0 flex-1 truncate text-right text-xs text-muted-foreground">{about()}</Text>
      </View>
      <Each of={props.account.windows} key={(window) => window.id}>
        {(window) => <Window window={window()} now={props.now} account={props.account.name} />}
      </Each>
      <If when={props.account.problem}>
        <View class="flex-row items-center gap-3">
          <Text class="min-w-0 flex-1 text-sm text-muted-foreground">{props.account.problem ?? ""}</Text>
          <If when={props.account.needsAccess}>
            <Button size="xs" variant="outline" label="Allow usage access" loading={saving()} onPress={() => void allow()} />
          </If>
          <If when={props.account.page}>
            {(page) => <Button size="xs" variant="outline" trailingIcon="external-link" label={page().label} onPress={() => void openPage(page().url)} />}
          </If>
        </View>
      </If>
      <If when={props.account.resets > 0 && props.account.instance}>
        <Resets account={props.account} now={props.now} />
      </If>
    </View>
  );
}

export function Limits(props: { limits: UsageLimits }) {
  const now = signal(Date.now());
  const clock = setInterval(() => now.set(Date.now()), 20_000);
  cleanup(() => clearInterval(clock));
  return (
    <View class="mx-auto w-full max-w-160 gap-3">
      <Each of={props.limits.accounts} key={(account) => account.key}>
        {(account) => <Account account={account()} now={now()} servers={props.limits.servers.length} />}
      </Each>
    </View>
  );
}
