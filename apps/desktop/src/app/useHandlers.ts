import { useRef, useState } from "react";

// biome-ignore lint/suspicious/noExplicitAny: handlers of any signature
type Handler = (...args: any[]) => unknown;
/** An object of functions (an interface works too). */
type Handlers<T> = { [K in keyof T]: Handler };

/** Functions that never change and always call what `latest` holds at that moment. */
export function stableHandlers<T extends Handlers<T>>(latest: { current: T }): T {
  const out = {} as Record<keyof T, Handler>;
  for (const name of Object.keys(latest.current) as (keyof T)[]) out[name] = (...args) => latest.current[name](...args);
  return out as T;
}

/**
 * The same handler functions on every render, so a memoized component does
 * not render again for them, while each call runs the newest version (and so
 * sees the current state). For event handlers only: they must not be called
 * while rendering.
 */
export function useHandlers<T extends Handlers<T>>(handlers: T): T {
  const latest = useRef(handlers);
  latest.current = handlers;
  return useState(() => stableHandlers(latest))[0];
}
