import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

export function useActiveWindow() {
  const [active, setActive] = useState(!document.hidden && document.hasFocus());
  useEffect(() => {
    let focused = document.hasFocus(),
      current = true;
    let unlisten: (() => void) | undefined;
    const update = () => {
      if (current) setActive(!document.hidden && focused);
    };
    const focus = () => {
      focused = true;
      update();
    };
    const blur = () => {
      focused = false;
      update();
    };
    const visibility = () => {
      focused = document.hasFocus();
      update();
    };
    window.addEventListener("focus", focus);
    window.addEventListener("blur", blur);
    document.addEventListener("visibilitychange", visibility);
    if (isTauri()) {
      const appWindow = getCurrentWindow();
      let receivedFocusEvent = false;
      void appWindow
        .onFocusChanged((event) => {
          receivedFocusEvent = true;
          focused = event.payload;
          update();
        })
        .then((stop) => {
          if (current) unlisten = stop;
          else stop();
        })
        .catch(() => {});
      void Promise.all([
        appWindow.isFocused(),
        appWindow.isVisible(),
        appWindow.isMinimized(),
      ])
        .then(([hasFocus, isVisible, isMinimized]) => {
          if (current && !receivedFocusEvent) {
            focused = hasFocus && isVisible && !isMinimized;
            update();
          }
        })
        .catch(() => {});
    }
    return () => {
      current = false;
      unlisten?.();
      window.removeEventListener("focus", focus);
      window.removeEventListener("blur", blur);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, []);
  return active;
}
