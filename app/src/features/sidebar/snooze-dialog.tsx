// "Custom…" of the snooze menu: a day and a time, or how long.
import { signal, Text, untracked, View } from "nsh";
import { navigate, type ChatRef } from "../../shell/api";
import { Button, Calendar, Dialog, Field, Input, Popover, Select, Tabs } from "../../ui";
import { act } from "./actions";

const asked = signal<ChatRef[] | null>(null);
export const askSnooze = (chats: ChatRef[]) => asked.set(chats);

const two = (number: number) => String(number).padStart(2, "0");
const dayOf = (date: Date) => `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
const timeOf = (date: Date) => `${two(date.getHours())}:${two(date.getMinutes())}`;
const units = { minutes: 60_000, hours: 3_600_000, days: 86_400_000 };
type Unit = keyof typeof units;

/** "14:30", "2:30 pm" or "9am" as minutes of the day. */
export function parseTime(text: string): number | null {
  const found = /^\s*(\d{1,2})(?::(\d{2}))?\s*(am|pm)?\s*$/i.exec(text);
  if (!found || (!found[2] && !found[3])) return null;
  const half = found[3]?.toLowerCase();
  const said = Number(found[1]);
  const minute = Number(found[2] ?? 0);
  if (minute > 59 || (half ? said < 1 || said > 12 : said > 23)) return null;
  return (half ? (said % 12) + (half === "pm" ? 12 : 0) : said) * 60 + minute;
}

/** The moment a day and a time name on this computer's clock, if both are right and it is still to come. */
export function momentOf(day: string, time: string, now: number): number | null {
  const [year, month, date] = day.split("-").map(Number);
  const minutes = parseTime(time);
  if (!year || !month || !date || minutes === null) return null;
  const at = new Date(year, month - 1, date, Math.floor(minutes / 60), minutes % 60).getTime();
  return at > now ? at : null;
}

const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const sayDay = (day: string) => {
  const [year, month, date] = day.split("-").map(Number);
  return `${months[month! - 1]} ${date}, ${year}`;
};

function Form(props: { chats: ChatRef[] }) {
  const start = new Date(Date.now() + 3_600_000);
  const mode = signal<"date" | "duration">("date");
  const day = signal(dayOf(start));
  const time = signal(timeOf(start));
  const choosing = signal(false);
  const amount = signal("2");
  const unit = signal<Unit>("hours");
  const problem = signal<string | null>(null);
  const close = () => asked.set(null);
  const submit = () => {
    const now = Date.now();
    const length = Number(amount().replace(",", ".")) * units[unit()];
    const until = mode() === "date" ? momentOf(day(), time(), now) : Number.isFinite(length) && length > 0 ? now + length : null;
    if (until === null) return problem.set(mode() === "date" ? "Choose a valid date and time in the future." : "Enter a positive duration.");
    const chats = untracked(() => props.chats);
    close();
    void act(chats, { verb: "snooze", until });
  };
  return (
    <Dialog
      open
      title="Custom snooze"
      description="Choose when snoozed threads return to your inbox."
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <Button variant="ghost-muted" icon="settings-2" label="Edit snooze options" onPress={() => { close(); navigate({ name: "settings", page: "threads" }); }} />
          <View class="flex-1" />
          <Button variant="outline" label="Cancel" onPress={close} />
          <Button label="Snooze" onPress={submit} />
        </>
      }
    >
      <Tabs
        variant="segmented"
        accessibilityLabel="Schedule type"
        value={mode()}
        tabs={[{ value: "date", label: "Date and time" }, { value: "duration", label: "Duration" }]}
        onChange={(value) => { mode.set(value === "duration" ? "duration" : "date"); problem.set(null); }}
      />
      <If when={mode() === "date"}>
        <View class="flex-row gap-3">
          <Field label="Date" class="flex-1">
            <Popover
              open={choosing()}
              onOpenChange={choosing.set}
              trigger={<Button variant="outline" trailingIcon="calendar" class="justify-between" label={sayDay(day())} accessibilityLabel={`Date, ${sayDay(day())}`} />}
            >
              <Calendar
                value={day()}
                from={dayOf(new Date())}
                onChange={(value) => {
                  if (typeof value === "string") day.set(value);
                  choosing.set(false);
                  problem.set(null);
                }}
              />
            </Popover>
          </Field>
          <Field label="Time" class="flex-1">
            <Input autoFocus accessibilityLabel="Time" value={time()} onChange={(value) => { time.set(value); problem.set(null); }} onSubmit={submit} />
          </Field>
        </View>
      </If>
      <If when={mode() === "duration"}>
        <View class="flex-row gap-3">
          <Field label="Snooze for" class="flex-1">
            <Input autoFocus accessibilityLabel="Snooze for" value={amount()} onChange={(value) => { amount.set(value); problem.set(null); }} onSubmit={submit} />
          </Field>
          <Field label="Unit" class="flex-1">
            <Select
              accessibilityLabel="Unit"
              value={unit()}
              options={[{ value: "minutes", label: "Minutes" }, { value: "hours", label: "Hours" }, { value: "days", label: "Days" }]}
              onChange={(value) => value in units && unit.set(value as Unit)}
            />
          </Field>
        </View>
      </If>
      <If when={problem()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="assertive">{problem()}</Text></If>
    </Dialog>
  );
}

export function SnoozeDialog() {
  return <If when={asked()}>{(chats) => <Form chats={chats()} />}</If>;
}
