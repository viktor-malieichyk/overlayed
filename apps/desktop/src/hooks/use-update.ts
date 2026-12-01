import { check, type Update } from "@tauri-apps/plugin-updater";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useRef, useState } from "react";

const CHECK_INTERVAL = 60 * 60 * 1000;
const MIN_CHECK_INTERVAL = 5 * 60 * 1000;

type UpdateStatus = "idle" | "checking" | "current" | "downloading" | "installing" | "check-error" | "install-error";

export const useUpdate = (enabled: boolean) => {
  const [version, setVersion] = useState<string | null>(null);
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const manualCheck = useRef<(() => Promise<void>) | null>(null);

  useEffect(() => {
    if (!enabled) return;

    let disposed = false;
    let lastCheck = -Infinity;
    let available: Update | null = null;
    let pending: Promise<Update | null> | null = null;
    let updating = false;

    const closeUpdate = (candidate: Update | null) => {
      void candidate?.close().catch(error => console.warn("Could not close updater resource", error));
    };

    const checkForUpdate = () => {
      if (pending) return pending;
      lastCheck = Date.now();
      pending = check({ timeout: 15000 })
        .then(result => {
          if (disposed) {
            closeUpdate(result);
            return null;
          }
          closeUpdate(available);
          available = result;
          setVersion(result?.version ?? null);
          if (result && !updating) setStatus("idle");
          return result;
        })
        .finally(() => {
          pending = null;
        });
      return pending;
    };

    const backgroundCheck = () => {
      if (disposed || pending || updating || available || Date.now() - lastCheck < MIN_CHECK_INTERVAL) return;
      void checkForUpdate().catch(error => console.warn("Could not check for updates", error));
    };

    manualCheck.current = async () => {
      if (disposed || updating) return;
      updating = true;
      setStatus("checking");
      let installing = false;
      try {
        const update = await checkForUpdate();
        if (disposed) return;
        if (!update) {
          setStatus("current");
          return;
        }
        installing = true;
        setStatus("downloading");
        await update.downloadAndInstall(
          event => {
            if (!disposed && event.event === "Finished") setStatus("installing");
          },
          { timeout: 120000 }
        );
      } catch (error) {
        console.error(installing ? "Could not install update" : "Could not check for updates", error);
        if (!disposed) setStatus(installing ? "install-error" : "check-error");
      } finally {
        updating = false;
        if (disposed) closeUpdate(available);
      }
    };

    setStatus("idle");
    setVersion(null);
    backgroundCheck();
    const interval = window.setInterval(backgroundCheck, CHECK_INTERVAL);
    const unlisten = getCurrentWebviewWindow().onFocusChanged(({ payload: focused }) => {
      if (focused) backgroundCheck();
    });

    return () => {
      disposed = true;
      manualCheck.current = null;
      if (!updating) closeUpdate(available);
      window.clearInterval(interval);
      void unlisten.then(remove => remove()).catch(error => console.warn("Could not remove updater listener", error));
    };
  }, [enabled]);

  return enabled ? { version, status, checkAndInstall: () => void manualCheck.current?.() } : null;
};
