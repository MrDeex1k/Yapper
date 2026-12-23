import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { Locale } from "@yapper/i18n";
import type { CurrentUser } from "@yapper/api";
import { AdmissionPanel } from "./admission-panel";
import { CatalogPanel } from "./catalog-panel";
import { ModerationPanel } from "./moderation-panel";
import { RolesPanel } from "./roles-panel";
import { isStaff, type StaffPanel } from "./staff";

type StaffPanelProps = {
  panel: StaffPanel | null;
  user: CurrentUser;
  locale: Locale;
  openAdmission: boolean;
  onAdmissionChange: (open: boolean) => void;
  onCatalogChange: () => Promise<unknown>;
  onClose: () => void;
  moderationTarget: { id: string; request: number };
  memberRevision: number;
};

export function StaffPanels(props: StaffPanelProps) {
  const [queryClient] = useState(() => new QueryClient());
  useEffect(() => () => queryClient.clear(), [queryClient]);
  return (
    <QueryClientProvider client={queryClient}>
      <OpenPanel {...props} />
    </QueryClientProvider>
  );
}

function OpenPanel({
  panel,
  user,
  locale,
  openAdmission,
  onAdmissionChange,
  onCatalogChange,
  onClose,
  moderationTarget,
  memberRevision,
}: StaffPanelProps) {
  if (panel === "moderation" && isStaff(user.participant)) {
    return (
      <ModerationPanel
        actor={user.participant}
        target={moderationTarget}
        revision={memberRevision}
        locale={locale}
        onClose={onClose}
      />
    );
  }
  const owner = user.participant.role === "owner";
  if (panel === "roles" && owner) {
    return (
      <RolesPanel
        actorId={user.participant.id}
        revision={memberRevision}
        locale={locale}
        onClose={onClose}
      />
    );
  }
  if (panel === "admission" && owner)
    return (
      <AdmissionPanel
        openAdmission={openAdmission}
        locale={locale}
        onAdmissionChange={onAdmissionChange}
        onClose={onClose}
      />
    );
  if (panel === "catalog" && isStaff(user.participant))
    return (
      <CatalogPanel
        catalog={user}
        canDelete={owner}
        locale={locale}
        onChanged={onCatalogChange}
        onClose={onClose}
      />
    );
  return null;
}
