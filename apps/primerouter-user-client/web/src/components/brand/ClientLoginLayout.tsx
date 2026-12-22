import type { ReactNode } from "react";
import { ExternalLink } from "lucide-react";
import { PrimeRouterMark } from "./PrimeRouterMark";

export function ClientLoginLayout({ productName, welcome, toolbar, children }: {
  productName: string;
  welcome: string;
  toolbar: ReactNode;
  children: ReactNode;
}) {
  return <main className="client-login">
    <section className="client-login-brand" aria-labelledby="client-login-welcome">
      <div className="client-login-brand-heading"><span>PrimeRouter</span><span>{productName}</span></div>
      <div className="client-login-brand-main">
        <PrimeRouterMark variant="dark" className="client-login-mark" />
        <h1 id="client-login-welcome">{welcome}</h1>
      </div>
      <a className="client-login-website" href="https://primerouter.com/" target="_blank" rel="noreferrer">PrimeRouter.com<ExternalLink className="size-3.5" /></a>
    </section>
    <section className="client-login-form-side" aria-label={productName}>
      <div className="client-login-toolbar">{toolbar}</div>
      <div className="client-login-body">{children}</div>
      <footer className="client-login-footer">© PrimeRouter</footer>
    </section>
  </main>;
}
