import { useEffect, useRef } from "react";
import { emit, listen } from "@tauri-apps/api/event";

/** Sent by a terminal's own window while it is used, so the main window does not count as idle. */
const IN_USE = "window-in-use";
/** At most one such message in this time; idle limits are whole minutes. */
const REPORT_EVERY_MS = 10_000;
const USE_EVENTS = ["keydown", "pointerdown", "wheel"] as const;

/** Calls `used` on keyboard or mouse use of this window; returns how to stop. */
function onUse(used: () => void): () => void {
  for (const e of USE_EVENTS) window.addEventListener(e, used, { capture: true, passive: true });
  return () => {
    for (const e of USE_EVENTS) window.removeEventListener(e, used, { capture: true });
  };
}

/** Passes the first call on, then at most one per `every` ms. */
export function throttled(send: () => void, every: number, now: () => number = Date.now): () => void {
  let last = Number.NEGATIVE_INFINITY;
  return () => {
    if (now() - last < every) return;
    last = now();
    send();
  };
}

/** For windows other than the main one: tells it that someone is working here. */
export function useReportUse() {
  useEffect(() => onUse(throttled(() => void emit(IN_USE).catch(() => {}), REPORT_EVERY_MS)), []);
}

/** Whether `minutes` without use have passed since `last` (ms); 0 minutes = never. */
export function idleExpired(last: number, now: number, minutes: number): boolean {
  return minutes > 0 && now - last >= minutes * 60_000;
}

/**
 * Locks saved passwords after `minutes` without keyboard or mouse use in
 * this window or a terminal's own window (master password, setting "Lock saved passwords after").
 * Calls `onLock` once per idle period; any use starts a new one.
 */
export function useIdleLock(minutes: number, enabled: boolean, onLock: () => void) {
  const last = useRef(Date.now());
  const fired = useRef(false);
  const lock = useRef(onLock);
  lock.current = onLock;

  useEffect(() => {
    const used = () => {
      last.current = Date.now();
      fired.current = false;
    };
    const stop = onUse(used);
    const unlisten = listen(IN_USE, used);
    return () => {
      stop();
      void unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!enabled || minutes <= 0) return;
    // A new limit counts from now, not from the last key press.
    last.current = Date.now();
    fired.current = false;
    const timer = window.setInterval(() => {
      if (!fired.current && idleExpired(last.current, Date.now(), minutes)) {
        fired.current = true;
        lock.current();
      }
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [enabled, minutes]);
}
