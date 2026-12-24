import { Text, View } from "nsh";
import { Button as Press, Tab, Tabs as Base } from "nsh/base";
import { cx, focusRing } from "./cx";
import { Icon, type IconName } from "./icon";

export interface BarTab {
  value: string;
  label: string;
  icon: IconName;
  badge?: number;
}

/** The main sections of the phone's app, at the bottom and clear of the system's bar. */
export function TabBar(props: { tabs: readonly BarTab[]; value: string; accessibilityLabel: string; onChange: (value: string) => void }) {
  return (
    <Base accessibilityLabel={props.accessibilityLabel} class="flex-row border-t border-border bg-card pb-[env(safe-area-inset-bottom)]">
      <Each of={props.tabs} key={(tab) => tab.value}>
        {(tab) => {
          const on = () => props.value === tab().value;
          return (
            <Tab
              selected={on()}
              accessibilityLabel={tab().badge ? `${tab().label}, ${tab().badge} need you` : tab().label}
              class={cx("min-h-16 flex-1 items-center justify-center gap-1", focusRing)}
              onPress={() => props.onChange(tab().value)}
            >
              <View class={cx("h-8 w-16 items-center justify-center rounded-full transition-colors duration-150", on() ? "bg-primary/24" : "bg-transparent")}>
                <Icon name={tab().icon} size="lg" tone={on() ? "foreground" : "muted"} />
                <If when={tab().badge}>
                  {(count) => (
                    <View class="absolute right-2.5 top-0 h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1">
                      <Text class="text-3xs font-semibold text-primary-foreground">{count() > 99 ? "99+" : String(count())}</Text>
                    </View>
                  )}
                </If>
              </View>
              <Text class={cx("text-xs font-medium", on() ? "text-foreground" : "text-muted-foreground")}>{tab().label}</Text>
            </Tab>
          );
        }}
      </Each>
    </Base>
  );
}

/** The one thing a page is there to start, over its content at the bottom right. */
export function FloatingButton(props: { icon: IconName; accessibilityLabel: string; onPress: () => void }) {
  return (
    <Press
      class={cx("absolute bottom-4 right-4 size-14 items-center justify-center rounded-2xl bg-primary shadow-popup transition duration-100 active:scale-[0.97] motion-reduce:transition-none", focusRing)}
      accessibilityLabel={props.accessibilityLabel}
      onPress={() => props.onPress()}
    >
      <Icon name={props.icon} size="xl" tone="primary-foreground" />
    </Press>
  );
}
