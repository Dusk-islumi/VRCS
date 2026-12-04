import { readFileSync } from "node:fs";
import { build } from "esbuild";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import * as ReactJsxRuntime from "react/jsx-runtime";

type JsonObject = Record<string, unknown>;

export type CapturedElement = {
  type: string;
  props: Record<string, unknown>;
};

type HookSlot =
  | { kind: "state"; value: unknown }
  | { kind: "ref"; ref: { current: unknown } }
  | { kind: "memo"; value: unknown; deps?: readonly unknown[] }
  | { kind: "effect"; deps?: readonly unknown[]; cleanup?: (() => void) | void; pending?: () => (() => void) | void };

type ComponentInstance = {
  hooks: HookSlot[];
};

function depsChanged(prev?: readonly unknown[], next?: readonly unknown[]): boolean {
  if (!prev || !next) return true;
  if (prev.length !== next.length) return true;
  for (let i = 0; i < prev.length; i += 1) {
    if (!Object.is(prev[i], next[i])) return true;
  }
  return false;
}

export function createModTranslator(locale: "zh-CN" | "en-US" = "zh-CN") {
  const upstream = (JSON.parse(
    readFileSync(new URL(`../../src/i18n/locales/${locale}.json`, import.meta.url), "utf8"),
  ) as { translation: JsonObject }).translation;
  const mod = JSON.parse(
    readFileSync(new URL(`../../src/mod/i18n/locales/${locale}.json`, import.meta.url), "utf8"),
  ) as JsonObject;

  function lookup(root: JsonObject, key: string): string | null {
    let current: unknown = root;
    for (const segment of key.split(".")) {
      if (!current || typeof current !== "object" || !(segment in current)) return null;
      current = (current as JsonObject)[segment];
    }
    return typeof current === "string" ? current : null;
  }

  return function t(key: string, params?: Record<string, unknown>): string {
    let text = lookup(mod, key) ?? lookup(upstream, key) ?? key;
    if (params) {
      for (const [paramKey, value] of Object.entries(params)) {
        text = text.replaceAll(`{{${paramKey}}}`, String(value));
      }
    }
    return text;
  };
}

export interface TestRenderer {
  mount: (element: React.ReactNode) => { html: string; portalsHtml: string[]; elements: CapturedElement[] };
  rerender: (element?: React.ReactNode) => { html: string; portalsHtml: string[]; elements: CapturedElement[] };
  unmount: () => void;
  getElements: () => CapturedElement[];
  getPortalElements: () => CapturedElement[];
  getHtml: () => string;
  getPortalsHtml: () => string[];
}

export async function bundleWithReactHarness<TMod>(
  entryAbsolutePath: string,
  options?: {
    locale?: "zh-CN" | "en-US";
    onCleanup?: (fn: () => void) => void;
  },
): Promise<{ mod: TMod; renderer: TestRenderer }> {
  const locale = options?.locale ?? "zh-CN";
  const t = createModTranslator(locale);
  const bridgeKey = `__modTestBridge_${Math.random().toString(36).slice(2)}`;

  const instances = new Map<string, ComponentInstance>();
  let activeInstance: ComponentInstance | null = null;
  let activeHookIndex = 0;
  let pendingEffects: Array<{ instance: ComponentInstance; slotIndex: number }> = [];
  let rootElement: React.ReactNode = null;
  let lastHtml = "";
  let lastPortalsHtml: string[] = [];
  let capturedElements: CapturedElement[] = [];
  let capturedPortalElements: CapturedElement[] = [];

  const PORTAL_TYPE = Symbol("TestPortal");

  function nextHook<T extends HookSlot>(init: () => T): { slot: T; index: number } {
    if (!activeInstance) {
      throw new Error("Hook called outside of test renderer component execution");
    }
    const index = activeHookIndex++;
    if (index >= activeInstance.hooks.length) {
      activeInstance.hooks.push(init());
    }
    return { slot: activeInstance.hooks[index] as T, index };
  }

  const reactShim = {
    Component: React.Component,
    Fragment: React.Fragment,
    StrictMode: React.StrictMode,
    createElement: React.createElement,
    createContext: React.createContext,
    forwardRef<P>(render: (props: P, ref: unknown) => React.ReactNode) {
      return (props: P) => render(props, null);
    },
    memo<T>(component: T) {
      return component;
    },
    useState<S>(initial: S | (() => S)) {
      const { slot } = nextHook(() => ({
        kind: "state" as const,
        value: typeof initial === "function" ? (initial as () => S)() : initial,
      }));
      const setState = (next: S | ((prev: S) => S)) => {
        slot.value = typeof next === "function" ? (next as (prev: S) => S)(slot.value as S) : next;
      };
      return [slot.value as S, setState] as const;
    },
    useReducer<S, A>(reducer: (state: S, action: A) => S, initial: S) {
      const { slot } = nextHook(() => ({ kind: "state" as const, value: initial }));
      const dispatch = (action: A) => {
        slot.value = reducer(slot.value as S, action);
      };
      return [slot.value as S, dispatch] as const;
    },
    useRef<T>(initial: T) {
      const { slot } = nextHook(() => ({ kind: "ref" as const, ref: { current: initial } }));
      return slot.ref as { current: T };
    },
    useMemo<T>(factory: () => T, deps?: readonly unknown[]) {
      const { slot } = nextHook(() => ({ kind: "memo" as const, value: factory(), deps }));
      if (depsChanged(slot.deps, deps)) {
        slot.value = factory();
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useCallback<T extends (...args: never[]) => unknown>(fn: T, deps?: readonly unknown[]) {
      const { slot } = nextHook(() => ({ kind: "memo" as const, value: fn, deps }));
      if (depsChanged(slot.deps, deps)) {
        slot.value = fn;
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useEffect(effect: () => (() => void) | void, deps?: readonly unknown[]) {
      const inst = activeInstance!;
      const { slot, index } = nextHook(() => ({
        kind: "effect" as const,
        deps: undefined as readonly unknown[] | undefined,
        cleanup: undefined as (() => void) | void,
        pending: undefined as (() => (() => void) | void) | undefined,
      }));
      if (slot.deps === undefined || depsChanged(slot.deps, deps)) {
        slot.deps = deps;
        slot.pending = effect;
        pendingEffects.push({ instance: inst, slotIndex: index });
      }
    },
    useLayoutEffect(effect: () => (() => void) | void, deps?: readonly unknown[]) {
      reactShim.useEffect(effect, deps);
    },
    useId() {
      const { slot } = nextHook(() => ({
        kind: "state" as const,
        value: `test-id-${Math.random().toString(36).slice(2, 8)}`,
      }));
      return slot.value as string;
    },
    useContext<T>(ctx: React.Context<T>) {
      return (ctx as unknown as { _currentValue?: T })._currentValue as T;
    },
    useImperativeHandle() {},
    useSyncExternalStore<T>(_subscribe: (onStoreChange: () => void) => () => void, getSnapshot: () => T) {
      return getSnapshot();
    },
  };

  const reactDomShim = {
    createPortal(children: React.ReactNode) {
      return React.createElement(PORTAL_TYPE as unknown as string, null, children);
    },
    flushSync<T>(fn: () => T) {
      return fn();
    },
  };

  function resolveNode(
    node: React.ReactNode,
    path: string,
    seenPaths: Set<string>,
    portals: React.ReactNode[],
    elementsSink: CapturedElement[],
  ): React.ReactNode {
    if (node === null || node === undefined || typeof node === "boolean") return null;
    if (typeof node === "string" || typeof node === "number") return node;
    if (Array.isArray(node)) {
      return node.map((child, idx) => {
        const keyPart =
          React.isValidElement(child) && child.key !== null ? `k:${String(child.key)}` : `i:${idx}`;
        return resolveNode(child, `${path}/${keyPart}`, seenPaths, portals, elementsSink);
      });
    }
    if (!React.isValidElement(node)) return node;

    const el = node as React.ReactElement<Record<string, unknown>>;
    const type = el.type as unknown;

    if (type === React.Fragment || type === React.StrictMode) {
      const resolvedFrag = resolveNode(
        el.props.children as React.ReactNode,
        `${path}/frag`,
        seenPaths,
        portals,
        elementsSink,
      );
      return Array.isArray(resolvedFrag)
        ? React.createElement(React.Fragment, el.key !== null ? { key: el.key } : null, ...resolvedFrag)
        : React.createElement(React.Fragment, el.key !== null ? { key: el.key } : null, resolvedFrag);
    }

    if (type === PORTAL_TYPE) {
      const portalResolved = resolveNode(
        el.props.children as React.ReactNode,
        `${path}/portal`,
        seenPaths,
        portals,
        capturedPortalElements,
      );
      portals.push(portalResolved);
      return null;
    }

    if (typeof type === "function") {
      seenPaths.add(path);
      let instance = instances.get(path);
      if (!instance) {
        instance = { hooks: [] };
        instances.set(path, instance);
      }
      const prevInstance = activeInstance;
      const prevHookIndex = activeHookIndex;
      activeInstance = instance;
      activeHookIndex = 0;
      let rendered: React.ReactNode;
      try {
        rendered = (type as (props: Record<string, unknown>) => React.ReactNode)(el.props);
      } finally {
        activeInstance = prevInstance;
        activeHookIndex = prevHookIndex;
      }
      return resolveNode(rendered, `${path}/r`, seenPaths, portals, elementsSink);
    }

    if (typeof type === "object" && type !== null && "render" in type && typeof (type as { render: unknown }).render === "function") {
      const fn = (type as { render: (p: Record<string, unknown>, r: null) => React.ReactNode }).render;
      const rendered = fn(el.props, null);
      return resolveNode(rendered, `${path}/f`, seenPaths, portals, elementsSink);
    }

    if (typeof type === "string") {
      elementsSink.push({ type, props: el.props });
      const { children, ...rest } = el.props;
      const resolvedChildren =
        children !== undefined
          ? resolveNode(children as React.ReactNode, `${path}/${type}`, seenPaths, portals, elementsSink)
          : undefined;
      if (resolvedChildren === undefined) {
        return React.createElement(type, { ...rest, key: el.key ?? undefined });
      }
      return Array.isArray(resolvedChildren)
        ? React.createElement(type, { ...rest, key: el.key ?? undefined }, ...resolvedChildren)
        : React.createElement(type, { ...rest, key: el.key ?? undefined }, resolvedChildren);
    }

    return el;
  }

  function runRender(element?: React.ReactNode) {
    if (element !== undefined) rootElement = element;
    const seenPaths = new Set<string>();
    const portals: React.ReactNode[] = [];
    pendingEffects = [];
    capturedElements = [];
    capturedPortalElements = [];

    const resolved = resolveNode(rootElement, "root", seenPaths, portals, capturedElements);

    // Cleanup unmounted component instances
    for (const [path, inst] of instances.entries()) {
      if (!seenPaths.has(path)) {
        for (const hook of inst.hooks) {
          if (hook.kind === "effect" && typeof hook.cleanup === "function") {
            hook.cleanup();
          }
        }
        instances.delete(path);
      }
    }

    lastHtml = renderToStaticMarkup(
      Array.isArray(resolved)
        ? React.createElement(React.Fragment, null, ...resolved)
        : React.createElement(React.Fragment, null, resolved),
    );
    lastPortalsHtml = portals.map((portal) =>
      renderToStaticMarkup(
        Array.isArray(portal)
          ? React.createElement(React.Fragment, null, ...portal)
          : React.createElement(React.Fragment, null, portal),
      ),
    );

    const effectsToRun = pendingEffects;
    pendingEffects = [];
    for (const { instance, slotIndex } of effectsToRun) {
      const hook = instance.hooks[slotIndex];
      if (hook?.kind === "effect" && hook.pending) {
        if (typeof hook.cleanup === "function") hook.cleanup();
        const fn = hook.pending;
        hook.pending = undefined;
        hook.cleanup = fn();
      }
    }

    return { html: lastHtml, portalsHtml: lastPortalsHtml, elements: capturedElements };
  }

  function unmount() {
    for (const inst of instances.values()) {
      for (const hook of inst.hooks) {
        if (hook.kind === "effect" && typeof hook.cleanup === "function") {
          hook.cleanup();
        }
      }
    }
    instances.clear();
  }

  Object.assign(globalThis, {
    [bridgeKey]: {
      react: reactShim,
      reactDom: reactDomShim,
      jsxRuntime: ReactJsxRuntime,
      t,
      locale,
    },
  });

  options?.onCleanup?.(() => {
    unmount();
    Reflect.deleteProperty(globalThis, bridgeKey);
  });

  const bundled = await build({
    entryPoints: [entryAbsolutePath],
    bundle: true,
    write: false,
    format: "esm",
    platform: "node",
    jsx: "automatic",
    define: {
      "import.meta.env.VITE_VRCS_SESSION_TOKEN": '""',
    },
    plugins: [{
      name: "mod-react-test-boundaries",
      setup(builder) {
        builder.onResolve({ filter: /\?raw$/ }, (args) => ({
          path: args.path,
          namespace: "mod-test-raw",
        }));
        builder.onLoad({ filter: /.*/, namespace: "mod-test-raw" }, () => ({
          contents: 'export default "";',
          loader: "js",
        }));
        builder.onResolve({ filter: /(?:\/i18n\/|^\.\/)catalog(?:\.ts)?$/ }, (args) => {
          if (args.path.startsWith("./") && !args.resolveDir.replaceAll("\\", "/").endsWith("/i18n")) {
            return null;
          }
          return {
            path: "i18n-catalog-stub",
            namespace: "mod-test-boundary",
          };
        });
        builder.onResolve({ filter: /\/mod\/i18n\/register(?:\.ts)?$/ }, () => ({
          path: "mod-i18n-register-stub",
          namespace: "mod-test-boundary",
        }));
        builder.onResolve(
          { filter: /^(react|react\/jsx-runtime|react-dom|react-i18next|@tauri-apps\/api\/core)$/ },
          (args) => ({ path: args.path, namespace: "mod-test-boundary" }),
        );
        builder.onLoad({ filter: /.*/, namespace: "mod-test-boundary" }, (args) => {
          if (args.path === "mod-i18n-register-stub") {
            return {
              contents: `
                export async function loadModLocaleTranslation() { return null; }
                export async function mergeModLocaleTranslation(_locale, base) { return base; }
              `,
            };
          }
          if (args.path === "i18n-catalog-stub") {
            return {
              contents: `
                export const localeCatalog = [
                  { _meta: { locale: "en-US", name: "English", direction: "ltr", status: "complete" } },
                  { _meta: { locale: "ja-JP", name: "日本語", direction: "ltr", status: "complete" } },
                  { _meta: { locale: "zh-CN", name: "简体中文", direction: "ltr", status: "complete" } },
                  { _meta: { locale: "zh-Hant", name: "繁體中文", direction: "ltr", status: "complete" } },
                ];
                export const supportedUiLocales = localeCatalog.map((item) => item._meta.locale);
                export async function loadLocaleResource() { throw new Error("not used in test"); }
              `,
            };
          }
          if (args.path === "react") {
            return {
              contents: `
                const r = globalThis.${bridgeKey}.react;
                export const {
                  Component, Fragment, StrictMode, createContext, createElement, forwardRef, memo,
                  useCallback, useContext, useEffect, useId, useImperativeHandle,
                  useLayoutEffect, useMemo, useReducer, useRef, useState, useSyncExternalStore,
                } = r;
                export default r;
              `,
            };
          }
          if (args.path === "react/jsx-runtime") {
            return {
              contents: `export const { Fragment, jsx, jsxs } = globalThis.${bridgeKey}.jsxRuntime;`,
            };
          }
          if (args.path === "react-dom") {
            return {
              contents: `export const { createPortal, flushSync } = globalThis.${bridgeKey}.reactDom;`,
            };
          }
          if (args.path === "react-i18next") {
            return {
              contents: `
                export const initReactI18next = { type: "3rdParty", init() {} };
                export const useTranslation = () => ({
                  t: globalThis.${bridgeKey}.t,
                  i18n: { resolvedLanguage: globalThis.${bridgeKey}.locale },
                });
              `,
            };
          }
          return {
            contents: `
              export class Channel { constructor() { this.onmessage = null; } }
              export class Resource { constructor(rid) { this.rid = rid; } async close() {} }
              export const isTauri = () => false;
              export const invoke = async () => undefined;
            `,
          };
        });
      },
    }],
  });

  const mod = (await import(
    `data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`
  )) as TMod;

  const renderer: TestRenderer = {
    mount: (element) => runRender(element),
    rerender: (element) => runRender(element),
    unmount,
    getElements: () => capturedElements,
    getPortalElements: () => capturedPortalElements,
    getHtml: () => lastHtml,
    getPortalsHtml: () => lastPortalsHtml,
  };

  return { mod, renderer };
}
