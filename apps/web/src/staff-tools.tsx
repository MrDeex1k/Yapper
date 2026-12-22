import { Component, lazy, Suspense, type ComponentProps, type ReactNode } from "react";
import { Button } from "@yapper/ui";
import { messages } from "@yapper/i18n";
import { isStaff } from "./staff";
import type * as Actions from "./server-actions";
import type * as Panels from "./staff-panels";

// Most people never moderate, so only owners and moderators download these tools.
const actions = () => import("./server-actions");
const LazyMemberMenu = lazy(async () => ({ default: (await actions()).MemberMenu }));
const LazyCategoryRowMenu = lazy(async () => ({ default: (await actions()).CategoryRowMenu }));
const LazyChannelRowMenu = lazy(async () => ({ default: (await actions()).ChannelRowMenu }));
const LazyPanels = lazy(async () => ({
  default: (await import("./staff-panels")).StaffPanels,
}));

/** Replaces tools that could not be loaded, without taking the conversation down with them. */
class Loaded extends Component<{ failed: ReactNode; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override render() {
    if (this.state.failed) return this.props.failed;
    return <Suspense fallback={null}>{this.props.children}</Suspense>;
  }
}

export function MemberMenu(props: ComponentProps<typeof Actions.MemberMenu>) {
  if (!isStaff(props.actor)) return null;
  return (
    <Loaded failed={null}>
      <LazyMemberMenu {...props} />
    </Loaded>
  );
}

export function CategoryRowMenu(props: ComponentProps<typeof Actions.CategoryRowMenu>) {
  return (
    <Loaded failed={null}>
      <LazyCategoryRowMenu {...props} />
    </Loaded>
  );
}

export function ChannelRowMenu(props: ComponentProps<typeof Actions.ChannelRowMenu>) {
  return (
    <Loaded failed={null}>
      <LazyChannelRowMenu {...props} />
    </Loaded>
  );
}

export function StaffPanels(props: ComponentProps<typeof Panels.StaffPanels>) {
  const t = messages[props.locale];
  return (
    <Loaded
      failed={
        props.panel && (
          <section className="inline-panel">
            <p className="error-message" role="alert">
              {t.errorUnavailable}
            </p>
            <Button onClick={() => location.reload()}>{t.reconnect}</Button>
          </section>
        )
      }
    >
      <LazyPanels {...props} />
    </Loaded>
  );
}
