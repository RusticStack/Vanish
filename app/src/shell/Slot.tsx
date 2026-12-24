// Each feature renders inside one of these: a failure stays in its area.
import { ErrorBoundary, Loading, type JSX } from "nsh";
import { Button, EmptyState, Spinner } from "../ui";

export function Slot(props: { name: string; children: JSX.Element }) {
  return (
    <ErrorBoundary
      fallback={(error, reset) => {
        console.error(`${props.name} failed`, error);
        return (
          <EmptyState
            icon="triangle-alert"
            title={`${props.name} could not be shown`}
            description={error instanceof Error ? error.message : String(error)}
            actions={<Button variant="outline" label="Try again" icon="refresh-cw" onPress={reset} />}
          />
        );
      }}
    >
      <Loading fallback={<Spinner class="m-auto" />}>{props.children}</Loading>
    </ErrorBoundary>
  );
}
