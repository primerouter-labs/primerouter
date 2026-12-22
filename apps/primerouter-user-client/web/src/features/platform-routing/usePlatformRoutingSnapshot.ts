import { useCallback, useEffect, useRef, useState } from "react";
import { clientErrorPresentation } from "../../shared/api/errors";
import { requestJson } from "../../shared/api/http";
import type { EditorData, PlatformPolicy } from "./policy";

export const platformRoutingPath = "/_primerouter/client/platform-routing";

export function usePlatformRoutingSnapshot(sessionKey: string | undefined, visible: boolean) {
  const [snapshot, setSnapshot] = useState<{
    sessionKey: string;
    ready: boolean;
    data?: EditorData;
    error?: string;
  }>();
  const inFlight = useRef<{ sessionKey: string; promise: Promise<void> } | undefined>(undefined);
  const current = snapshot?.sessionKey === sessionKey ? snapshot : undefined;

  const refresh = useCallback((key: string, showLocal = false) => {
    if (inFlight.current?.sessionKey === key) return inFlight.current.promise;

    const promise = requestJson<EditorData>(platformRoutingPath)
      .then(data => {
        if (inFlight.current?.promise !== promise) return;
        setSnapshot({ sessionKey: key, ready: true, data });
      })
      .catch(cause => {
        if (inFlight.current?.promise !== promise) return;
        const error = clientErrorPresentation(cause).title;
        setSnapshot({ sessionKey: key, ready: false, error });
      })
      .finally(() => {
        if (inFlight.current?.promise === promise) inFlight.current = undefined;
      });

    inFlight.current = { sessionKey: key, promise };
    if (showLocal) {
      void requestJson<EditorData | null>(platformRoutingPath + "/preview")
        .then(data => {
          if (data && inFlight.current?.promise === promise) {
            setSnapshot(previous => previous?.sessionKey === key ? previous : { sessionKey: key, ready: false, data });
          }
        })
        .catch(cause => console.error("Routing preview failed", cause));
    }
    return promise;
  }, []);

  useEffect(() => {
    if (visible && sessionKey && !current) void refresh(sessionKey, true);
  }, [current, refresh, sessionKey, visible]);

  function reset() {
    inFlight.current = undefined;
    setSnapshot(undefined);
  }

  function updatePolicy(key: string, policy: PlatformPolicy) {
    if (inFlight.current?.sessionKey === key) inFlight.current = undefined;
    setSnapshot(previous => previous?.sessionKey === key && previous.data
      ? { ...previous, data: { ...previous.data, policy }, error: undefined }
      : previous);
  }

  return { snapshot: current, refresh, reset, updatePolicy };
}
