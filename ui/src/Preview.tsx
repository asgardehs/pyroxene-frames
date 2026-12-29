import { useEffect, useRef } from "react";
import * as engine from "./engine";

// How a custom scheme is written differs: WebView2 has it as a host name.
const HOME = navigator.userAgent.includes("Windows") ? "http://preview.localhost/" : "preview://localhost/";

const ELSEWHERE = "elsewhere";

// The tree and the editor are beside it already.
const HERE = "header, .columns > nav, .steps, .skip { display: none } .columns { display: block } main { padding: .5rem 1.5rem 3rem }";

interface Props {
  page: { html: string; output: string } | null;
  /** Called with a page's name on the website, or with an address outside it. */
  onLink: (to: { page: string } | { address: string }) => void;
}

/**
 * The page as it would be published. It's someone's document, so it gets a frame without scripts: `sandbox` turns them off,
 * and the window's own content security policy, which the frame inherits, does so again. Without `allow-same-origin` this
 * component couldn't put a new version in and leave the scroll position alone.
 */
export function Preview({ page, onLink }: Props) {
  const frame = useRef<HTMLIFrameElement>(null);
  const shown = useRef("");
  const go = useRef((_address: string) => {});
  go.current = (address) => {
    if (!address.startsWith(HOME)) return;
    const { pathname, hash, searchParams } = new URL(address);
    const elsewhere = searchParams.get(ELSEWHERE);
    if (elsewhere) return onLink({ address: elsewhere });
    const name = decodeURIComponent(pathname.slice(1));
    if (name !== shown.current) return onLink({ page: name });
    if (hash) frame.current?.contentDocument?.getElementById(decodeURIComponent(hash.slice(1)))?.scrollIntoView();
  };

  useEffect(() => {
    const listening = engine.onLink((address) => go.current(address));
    return () => void listening.then((stop) => stop());
  }, []);

  useEffect(() => {
    const document = frame.current?.contentDocument;
    if (!document) return;
    // a parsed document is inert: nothing in it runs or loads before it's in the frame
    const parsed = new DOMParser().parseFromString(page?.html ?? "", "text/html");
    const base = parsed.createElement("base");
    base.href = HOME + (page?.output ?? "");
    const style = parsed.createElement("style");
    style.textContent = HERE;
    parsed.head.prepend(base);
    parsed.head.append(style);
    for (const link of parsed.querySelectorAll<HTMLAnchorElement>("a[href]")) {
      // the frame can't go there, so without this a click would do nothing at all
      if (!link.href.startsWith(HOME)) link.href = `${HOME}?${ELSEWHERE}=${encodeURIComponent(link.href)}`;
    }
    // the style sheet stays, so the page doesn't flash
    if (shown.current === page?.output) document.body.replaceWith(document.adoptNode(parsed.body));
    else {
      document.replaceChild(document.adoptNode(parsed.documentElement), document.documentElement);
      document.defaultView?.scrollTo(0, 0);
    }
    shown.current = page?.output ?? "";
    // WebView2 tells us about a click. WebKit doesn't in a frame without scripts, and there it's Rust that sees where the link
    // goes (`onLink`).
    document.onclick = (event) => {
      const link = (event.target as Element | null)?.closest?.("a[href]");
      if (!link) return;
      event.preventDefault();
      go.current((link as HTMLAnchorElement).href);
    };
  }, [page]);

  return <iframe ref={frame} title="Preview" sandbox="allow-same-origin" className="preview" />;
}
