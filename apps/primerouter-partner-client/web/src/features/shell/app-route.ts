export type AppView = "accounts" | "errors" | "proxies" | "clash-nodes" | "trust";

const VIEW_PATHS: Record<AppView, string> = {
  accounts: "/accounts",
  errors: "/errors",
  proxies: "/proxies",
  "clash-nodes": "/clash-nodes",
  trust: "/tee-trust"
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
