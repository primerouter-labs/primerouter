import { APP_VIEW, type AppView } from "../../constants/domain";

export { APP_VIEW, type AppView };

const VIEW_PATHS: Record<AppView, string> = {
  [APP_VIEW.ACCOUNTS]: "/accounts",
  [APP_VIEW.ERRORS]: "/errors",
  [APP_VIEW.PROXIES]: "/proxies",
  [APP_VIEW.CLASH_NODES]: "/clash-nodes",
  [APP_VIEW.TRUST]: "/tee-trust"
};

const PATH_VIEWS = new Map(
  Object.entries(VIEW_PATHS).map(([view, path]) => [path, view as AppView])
);

export function appViewPath(view: AppView): string {
  return VIEW_PATHS[view];
}

export function appViewForPath(pathname: string): AppView | null {
  const normalized = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  return PATH_VIEWS.get(normalized) ?? null;
}
