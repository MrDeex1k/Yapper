import type { Channel, CurrentUser, Participant } from "@yapper/api";

export type StaffPanel = "admission" | "catalog" | "moderation" | "roles";
export type ModerationNotice = "moderationSaved" | "voiceTargetGone";

export function isStaff(participant: Participant) {
  return participant.role === "owner" || participant.role === "moderator";
}

export function groupedChannels(
  catalog: Pick<CurrentUser, "categories" | "channels">,
  kind: Channel["kind"],
) {
  const channels = catalog.channels.filter(
    (channel) => channel.kind === kind && (kind === "text" || !channel.archived),
  );
  return [{ id: "", name: "" }, ...catalog.categories]
    .map((category) => ({
      ...category,
      channels: channels.filter((channel) => channel.categoryId === category.id),
    }))
    .filter((category) => category.channels.length > 0);
}
