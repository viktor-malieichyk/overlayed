import { useTranslation } from "@/i18n";
import type { useUpdate } from "@/hooks/use-update";
import { Download } from "lucide-react";
import { Button } from "./ui/button";

export const Updater = ({ version, status, checkAndInstall }: NonNullable<ReturnType<typeof useUpdate>>) => {
  const t = useTranslation();
  const busy = status === "checking" || status === "downloading" || status === "installing";
  const messages = {
    idle: version ? `${t("Update available")} ${version}` : null,
    checking: t("Checking for updates..."),
    current: t("You're up to date."),
    downloading: t("Downloading update..."),
    installing: t("Installing update..."),
    "check-error": t("Could not check for updates. Try again."),
    "install-error": t("Could not install the update. Try again."),
  };
  const failed = status === "check-error" || status === "install-error";

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
      <Button size="sm" variant="outline" disabled={busy} onClick={checkAndInstall}>
        <Download size={16} aria-hidden="true" className="mr-2" />
        {t("Check for updates")}
      </Button>
      <span className={failed ? "text-red-400" : "text-zinc-400"} role="status">
        {messages[status]}
      </span>
    </div>
  );
};
